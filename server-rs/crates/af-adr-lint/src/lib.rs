#![forbid(unsafe_code)]

pub mod comments;
pub mod common_tokens;
pub mod core_workspace;
pub mod dead_write;
pub mod design_values;
pub mod diff;
pub mod lexer;
pub mod manifests;
pub mod rejection_pairing;
pub mod repo_guards;
pub mod rules;
pub mod secret_names;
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
use crate::core_workspace::{check_core_diffs, is_core_path};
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
    DOC_REFS_LIST, DOC_REFS_RULE, DOC_REFS_RULE_SOURCE, DS_SHARED_PARTS_LIST,
    DS_SHARED_PARTS_MANIFEST, DS_SHARED_PARTS_RULE, DS_SHARED_PARTS_RULE_SOURCE, DsDiffContext,
    PROVIDER_NAMES_LIST, PROVIDER_NAMES_RULE, PROVIDER_NAMES_RULE_SOURCE, RuleContext,
    StagedOverlay, check_doc_refs_list_diff, check_doc_refs_repo_with_tracked,
    check_ds_shared_parts_list_diff, check_ds_shared_parts_manifest_shrink_only,
    check_ds_shared_parts_repo_with_tracked, check_file_diff, check_g1_pending_list,
    check_gallery_pending_list, check_provider_names_list_diff,
    check_provider_names_repo_with_tracked, check_server_test_time_lists_diff,
    check_server_test_time_repo, check_unrun_tests_list_diff, check_unrun_tests_repo,
    ds_guard_is_disabled, tracked_files,
};
use crate::text::parallel_flat_map;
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
    pub skip_vertical_slice_dod: bool,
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
    let run_diff_repo_checks = matches!(
        config.diff_source,
        Some(DiffSource::Staged | DiffSource::Base(_))
    );
    let ds_guard_enabled = !ds_guard_is_disabled();
    let need_unrun_tests =
        run_diff_repo_checks || config.check_pending_zero || config.check_repo_guards;
    let need_doc_refs = run_diff_repo_checks || config.check_repo_guards;
    let need_provider_names = run_diff_repo_checks || config.check_repo_guards;
    let need_ds_shared_parts =
        ds_guard_enabled && (run_diff_repo_checks || config.check_repo_guards);
    let ds_repo_check_needed = need_ds_shared_parts
        && (config.check_repo_guards
            || config.repo_root.join(DS_SHARED_PARTS_MANIFEST).exists()
            || config.repo_root.join(DS_SHARED_PARTS_LIST).exists()
            || config.repo_root.join(DS_SHARED_PARTS_RULE_SOURCE).exists());
    let need_server_test_time = run_diff_repo_checks || config.check_repo_guards;
    let (server_test_time_base, server_test_time_staged) = match &config.diff_source {
        Some(DiffSource::Staged) => ("HEAD".to_string(), true),
        Some(DiffSource::Base(base)) => (base.clone(), false),
        _ if config.check_repo_guards => match &config.repo_guards_base {
            Some(base) => (base.clone(), false),
            None => ("main".to_string(), false),
        },
        _ => ("main".to_string(), false),
    };
    let (repo_guard_base, repo_guard_staged) = if let Some(base) = &config.repo_guards_base {
        (base.clone(), false)
    } else if matches!(config.diff_source, Some(DiffSource::Staged)) {
        ("HEAD".to_string(), true)
    } else if let Some(DiffSource::Base(base)) = &config.diff_source {
        (base.clone(), false)
    } else {
        ("main".to_string(), false)
    };

    let (diff_res, unrun_res, doc_and_provider_res, server_test_time_res, repo_guard_res) =
        std::thread::scope(|scope| {
            let diff_h = config.diff_source.as_ref().map(|source| {
                scope.spawn(
                    move || -> Result<(Vec<Violation>, Option<DsDiffContext>), String> {
                        let mut local = Vec::new();
                        let diff_text = load_diff_text(&config.repo_root, source)?;
                        let (core_diffs, file_diffs): (Vec<_>, Vec<_>) =
                            parse_unified_diff(&diff_text)
                                .into_iter()
                                .partition(|diff| diff.target_path().is_some_and(is_core_path));
                        check_core_diffs(&config.repo_root, source, &core_diffs, &mut local)?;
                        let per_file = parallel_flat_map(&file_diffs, 8, |file_diff, out| {
                            let content = load_file_content(&config.repo_root, source, file_diff);
                            let mut fv = Vec::new();
                            check_file_diff(file_diff, content.as_deref(), &rule_ctx, &mut fv);
                            out.push((content, fv));
                        });
                        let mut contents = Vec::with_capacity(file_diffs.len());
                        for (content, fv) in per_file {
                            local.extend(fv);
                            contents.push(content);
                        }
                        check_gallery_pending_list(&file_diffs, &mut local);
                        check_unrun_tests_list_diff(&file_diffs, &mut local);
                        check_doc_refs_list_diff(&file_diffs, &mut local);
                        check_provider_names_list_diff(&file_diffs, &mut local);
                        if ds_guard_enabled {
                            check_ds_shared_parts_list_diff(&file_diffs, &mut local);
                            check_ds_shared_parts_manifest_shrink_only(
                                &config.repo_root,
                                &file_diffs,
                                source,
                                &mut local,
                            )?;
                        }
                        check_server_test_time_lists_diff(&file_diffs, &mut local);
                        check_g1_pending_list(&file_diffs, &mut local);
                        check_g3_pending_diff(&file_diffs, &mut local);
                        check_dead_write_baseline_shrink_only(
                            &config.repo_root,
                            &file_diffs,
                            source,
                            &mut local,
                        )?;
                        let ds_ctx = need_ds_shared_parts.then(|| {
                            let diff_paths = file_diffs
                                .iter()
                                .flat_map(|diff| {
                                    [diff.old_path.as_deref(), diff.new_path.as_deref()]
                                })
                                .flatten()
                                .map(ToString::to_string)
                                .collect();
                            let overlay = matches!(source, DiffSource::Staged).then(|| {
                                StagedOverlay::from_diff(&config.repo_root, &file_diffs, &contents)
                            });
                            DsDiffContext {
                                diff_paths,
                                overlay,
                            }
                        });
                        let loaded_files: Vec<(&crate::diff::FileDiff, Option<&str>)> = file_diffs
                            .iter()
                            .zip(contents.iter())
                            .map(|(diff, content)| (diff, content.as_deref()))
                            .collect();
                        check_rejection_test_pairing(
                            Some((&config.repo_root, source)),
                            &loaded_files,
                            None,
                            &mut local,
                        );
                        check_class_ab_and_unship_diff(&loaded_files, &mut local);
                        if config.check_vertical_slice
                            || (!config.skip_vertical_slice_dod
                                && matches!(
                                    source,
                                    DiffSource::Base(_)
                                        | DiffSource::Range(_)
                                        | DiffSource::DiffFile(_)
                                ))
                        {
                            check_vertical_slice_dod(&loaded_files, &mut local);
                        }
                        check_pending_file_zero(
                            &config.repo_root,
                            G3_PENDING_PATH,
                            G3_PENDING_ZERO_RULE,
                            false,
                            &mut local,
                        );
                        Ok((local, ds_ctx))
                    },
                )
            });

            let unrun_h = need_unrun_tests.then(|| {
                scope.spawn(|| -> Vec<Violation> {
                    let mut local = Vec::new();
                    check_unrun_tests_repo(&config.repo_root, &mut local);
                    local
                })
            });

            let tracked_needed = (need_doc_refs
                && (config.repo_root.join(DOC_REFS_LIST).exists()
                    || config.repo_root.join(DOC_REFS_RULE_SOURCE).exists()))
                || (need_provider_names
                    && (config.repo_root.join(PROVIDER_NAMES_LIST).exists()
                        || config.repo_root.join(PROVIDER_NAMES_RULE_SOURCE).exists()))
                || ds_repo_check_needed;
            let doc_and_provider_h = tracked_needed.then(|| {
                type TrackedScanResult = (Vec<Violation>, Vec<Violation>, Option<Vec<String>>);
                scope.spawn(|| -> Result<TrackedScanResult, String> {
                    let tracked = match tracked_files(&config.repo_root) {
                        Ok(t) => t,
                        Err(message) => {
                            let mut dv = Vec::new();
                            let mut pv = Vec::new();
                            if need_doc_refs
                                && (config.repo_root.join(DOC_REFS_LIST).exists()
                                    || config.repo_root.join(DOC_REFS_RULE_SOURCE).exists())
                            {
                                dv.push(Violation {
                                    rule: DOC_REFS_RULE,
                                    path: DOC_REFS_LIST.to_string(),
                                    line: 1,
                                    message: message.clone(),
                                });
                            }
                            if need_provider_names
                                && (config.repo_root.join(PROVIDER_NAMES_LIST).exists()
                                    || config.repo_root.join(PROVIDER_NAMES_RULE_SOURCE).exists())
                            {
                                pv.push(Violation {
                                    rule: PROVIDER_NAMES_RULE,
                                    path: PROVIDER_NAMES_LIST.to_string(),
                                    line: 1,
                                    message: message.clone(),
                                });
                            }
                            if ds_repo_check_needed {
                                pv.push(Violation {
                                    rule: DS_SHARED_PARTS_RULE,
                                    path: DS_SHARED_PARTS_LIST.to_string(),
                                    line: 1,
                                    message,
                                });
                            }
                            return Ok((dv, pv, None));
                        }
                    };
                    let (dv, pv) = std::thread::scope(|inner| {
                        let dh = need_doc_refs.then(|| {
                            inner.spawn(|| {
                                let mut local = Vec::new();
                                check_doc_refs_repo_with_tracked(
                                    &config.repo_root,
                                    &tracked,
                                    &mut local,
                                );
                                local
                            })
                        });
                        let ph = need_provider_names.then(|| {
                            inner.spawn(|| {
                                let mut local = Vec::new();
                                check_provider_names_repo_with_tracked(
                                    &config.repo_root,
                                    &tracked,
                                    &mut local,
                                );
                                local
                            })
                        });
                        let dv = dh
                            .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))
                            .transpose()?
                            .unwrap_or_default();
                        let pv = ph
                            .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))
                            .transpose()?
                            .unwrap_or_default();
                        Ok::<_, String>((dv, pv))
                    })?;
                    Ok((dv, pv, need_ds_shared_parts.then_some(tracked)))
                })
            });

            let server_tt_h = need_server_test_time.then(|| {
                let base = server_test_time_base.clone();
                scope.spawn(move || -> Vec<Violation> {
                    let mut local = Vec::new();
                    check_server_test_time_repo(
                        &config.repo_root,
                        Some(&base),
                        server_test_time_staged,
                        &mut local,
                    );
                    local
                })
            });

            let rg_h = config.check_repo_guards.then(|| {
                let base = repo_guard_base.clone();
                scope.spawn(move || -> Result<Vec<Violation>, String> {
                    let mut local = Vec::new();
                    let guard_cfg =
                        RepoGuardConfig::new(config.repo_root.clone(), base, repo_guard_staged);
                    check_repo_guards(&guard_cfg, &mut local)?;
                    Ok(local)
                })
            });

            let diff_res = diff_h
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("worker thread panicked".to_string()))
                })
                .unwrap_or_else(|| Ok((Vec::new(), None)));
            let unrun_res = unrun_h
                .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))
                .unwrap_or_else(|| Ok(Vec::new()));
            let doc_and_provider_res = doc_and_provider_h
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("worker thread panicked".to_string()))
                })
                .unwrap_or_else(|| Ok((Vec::new(), Vec::new(), None)));
            let server_test_time_res = server_tt_h
                .map(|h| h.join().map_err(|_| "worker thread panicked".to_string()))
                .unwrap_or_else(|| Ok(Vec::new()));
            let repo_guard_res = rg_h
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("worker thread panicked".to_string()))
                })
                .unwrap_or_else(|| Ok(Vec::new()));
            (
                diff_res,
                unrun_res,
                doc_and_provider_res,
                server_test_time_res,
                repo_guard_res,
            )
        });

    let (diff_violations, ds_ctx) = diff_res?;
    violations.extend(diff_violations);
    violations.extend(unrun_res?);
    let (doc_ref_violations, provider_violations, ds_tracked) = doc_and_provider_res?;
    violations.extend(doc_ref_violations);
    violations.extend(provider_violations);
    if need_ds_shared_parts && let Some(tracked) = ds_tracked.as_deref() {
        check_ds_shared_parts_repo_with_tracked(
            &config.repo_root,
            tracked,
            config.check_repo_guards,
            ds_ctx.as_ref(),
            &mut violations,
        );
    }
    violations.extend(server_test_time_res?);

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

    violations.extend(repo_guard_res?);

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
    Ok(violations)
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
    check_provider_names_list_diff(&file_diffs, &mut violations);
    check_ds_shared_parts_list_diff(&file_diffs, &mut violations);
    check_server_test_time_lists_diff(&file_diffs, &mut violations);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-adr-lint-lib-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn base_config(
        repo_root: PathBuf,
        diff_file: PathBuf,
        skip_vertical_slice_dod: bool,
    ) -> LintConfig {
        LintConfig {
            repo_root,
            diff_source: Some(DiffSource::DiffFile(diff_file)),
            check_manifests: false,
            check_design_tokens: false,
            check_repo_guards: false,
            repo_guards_base: None,
            allow_legacy_ts: false,
            check_pending_zero: false,
            check_vertical_slice: false,
            skip_vertical_slice_dod,
            check_dead_writes: false,
            dead_write_mode: DeadWriteMode::Ratchet,
            dead_write_format: DeadWriteFormat::Text,
            dead_write_baseline: None,
        }
    }

    #[test]
    fn diff_file_handles_non_utf8_bytes() {
        let dir = make_temp_dir("latin1");
        let diff_path = dir.join("patch.diff");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(
            b"diff --git a/sample.rs b/sample.rs\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/sample.rs\n@@ -0,0 +1,2 @@\n+pub fn ok() -> &'static str { \"",
        );
        bytes.push(0xe9);
        bytes.extend_from_slice(b"\" }\n+// bad\n");
        fs::write(&diff_path, &bytes).expect("write diff");
        fs::write(
            dir.join("sample.rs"),
            b"pub fn ok() -> &'static str { \"\xe9\" }\n// bad\n",
        )
        .expect("write sample");

        let violations = run_lint(&base_config(dir.clone(), diff_path, true)).expect("run lint");
        assert!(
            violations.iter().any(|v| v.path == "sample.rs"),
            "expected comment violation in non-utf8 diff file, got: {violations:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn diff_file_skip_vertical_slice_dod_matches_staged() {
        let dir = make_temp_dir("vs-dod");
        let rel = "app/apps/web/src/components/SampleCard.tsx";
        let full = dir.join(rel);
        fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        fs::write(
            &full,
            "export function SampleCard() {\n  return <div>ok</div>;\n}\n",
        )
        .expect("write tsx");
        let diff_path = dir.join("ui.diff");
        fs::write(
            &diff_path,
            format!(
                "diff --git a/{rel} b/{rel}\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,3 @@\n+export function SampleCard() {{\n+  return <div>ok</div>;\n+}}\n"
            ),
        )
        .expect("write diff");

        let strict = run_lint(&base_config(dir.clone(), diff_path.clone(), false)).expect("strict");
        assert!(
            strict
                .iter()
                .any(|v| v.rule == "ADR-0029-VERTICAL-SLICE-DOD"),
            "expected vertical slice dod without skip flag, got: {strict:?}"
        );

        let fast = run_lint(&base_config(dir.clone(), diff_path, true)).expect("fast");
        assert!(
            !fast.iter().any(|v| v.rule == "ADR-0029-VERTICAL-SLICE-DOD"),
            "expected no vertical slice dod with skip flag, got: {fast:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
