use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use af_adr_lint::diff::{DiffSource, FileDiff, FileStatus};

use crate::baseline::{ArchBaseline, parse_baseline_json};
use crate::glob::normalize_posix_path;
use crate::schema::{ArchRulesConfig, ArchViolation, GraphPolicy, RuleMode};
use crate::toml_io::parse_rules_toml;

pub const META_WEAKENED_RULE_ID: &str = "ARCH-META-POLICY-WEAKENED";

pub fn check_meta_policy_weakening(
    repo_root: &Path,
    config_rel_path: &str,
    baseline_rel_path: &str,
    diff_source: &DiffSource,
    file_diffs: &[FileDiff],
    current_config: &ArchRulesConfig,
    current_baseline: Option<&ArchBaseline>,
) -> Vec<ArchViolation> {
    let mut violations = Vec::new();
    let norm_config = normalize_posix_path(config_rel_path);
    let norm_baseline = normalize_posix_path(baseline_rel_path);
    let base_ref = resolve_base_ref(repo_root, diff_source);

    for file_diff in file_diffs {
        let path = file_diff
            .target_path()
            .map(normalize_posix_path)
            .unwrap_or_default();

        if path == norm_config {
            if file_diff.status == FileStatus::Deleted {
                violations.push(meta_violation(
                    &path,
                    "config_deleted",
                    "deleting arch-rules.toml weakens architecture policy",
                ));
                continue;
            }
            if let Some(ref base) = base_ref
                && let Some(old_raw) = git_show_file(repo_root, base, &norm_config)
                && let Ok(old_cfg) = parse_rules_toml(&old_raw)
            {
                compare_configs_for_weakening(&path, &old_cfg, current_config, &mut violations);
            }
        }

        if path == norm_baseline {
            if file_diff.status == FileStatus::Deleted {
                continue;
            }
            if let Some(ref base) = base_ref
                && let Some(old_raw) = git_show_file(repo_root, base, &norm_baseline)
                && let Ok(old_bl) = parse_baseline_json(&old_raw)
                && let Some(cur_bl) = current_baseline
            {
                let added = cur_bl.added_entries_compared_to(&old_bl);
                if !added.is_empty() {
                    violations.push(meta_violation(
                        &path,
                        &format!("baseline_expanded:{}", added.len()),
                        &format!(
                            "baseline expanded by {} new entry(s); baseline may only shrink monotonically",
                            added.len()
                        ),
                    ));
                }
            }
        }

        if path.starts_with(".agent-flow/fixtures/") && file_diff.status == FileStatus::Deleted {
            violations.push(meta_violation(
                &path,
                &format!("fixture_deleted:{path}"),
                &format!("deleting paired rule fixture '{path}' weakens policy verification"),
            ));
        }

        if path.starts_with(".agent-flow/checks/") && file_diff.status == FileStatus::Deleted {
            violations.push(meta_violation(
                &path,
                &format!("adapter_deleted:{path}"),
                &format!("deleting project adapter '{path}' weakens policy enforcement"),
            ));
        }
    }

    violations.sort();
    violations.dedup();
    violations
}

pub fn compare_configs_for_weakening(
    config_path: &str,
    old_cfg: &ArchRulesConfig,
    new_cfg: &ArchRulesConfig,
    violations: &mut Vec<ArchViolation>,
) {
    let old_repo_excludes: BTreeSet<&str> = old_cfg
        .repo
        .exclude_globs
        .iter()
        .map(String::as_str)
        .collect();
    for glob in &new_cfg.repo.exclude_globs {
        if !old_repo_excludes.contains(glob.as_str()) {
            violations.push(meta_violation(
                config_path,
                &format!("repo_exclude_added:{glob}"),
                &format!("adding repo exclude_glob '{glob}' widens rule exclusions"),
            ));
        }
    }

    let new_by_id: BTreeMap<&str, _> = new_cfg
        .rules
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();

    for old_rule in &old_cfg.rules {
        if !old_rule.enabled {
            continue;
        }
        let Some(new_rule) = new_by_id.get(old_rule.id.as_str()) else {
            violations.push(meta_violation(
                config_path,
                &format!("rule_deleted:{}", old_rule.id),
                &format!("rule '{}' was removed from policy", old_rule.id),
            ));
            continue;
        };

        if !new_rule.enabled {
            violations.push(meta_violation(
                config_path,
                &format!("rule_disabled:{}", old_rule.id),
                &format!("rule '{}' was disabled (enabled = false)", old_rule.id),
            ));
        }

        if new_rule.mode.strength() < old_rule.mode.strength() {
            violations.push(meta_violation(
                config_path,
                &format!(
                    "mode_downgraded:{}:{}->{}",
                    old_rule.id,
                    old_rule.mode.as_str(),
                    new_rule.mode.as_str()
                ),
                &format!(
                    "rule '{}' mode weakened from '{}' to '{}'",
                    old_rule.id,
                    old_rule.mode.as_str(),
                    new_rule.mode.as_str()
                ),
            ));
        }

        if old_rule.graph_policy == Some(GraphPolicy::LayerDeny)
            && old_rule.transitive
            && !new_rule.transitive
        {
            violations.push(meta_violation(
                config_path,
                &format!("transitive_disabled:{}", old_rule.id),
                &format!(
                    "layer_deny rule '{}' disabled transitive closure enforcement",
                    old_rule.id
                ),
            ));
        }

        let old_excludes: BTreeSet<&str> = old_rule
            .exclude_globs
            .iter()
            .map(String::as_str)
            .collect();
        for glob in &new_rule.exclude_globs {
            if !old_excludes.contains(glob.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("rule_exclude_added:{}:{glob}", old_rule.id),
                    &format!(
                        "rule '{}' widened exclude_globs with '{glob}'",
                        old_rule.id
                    ),
                ));
            }
        }

        if !old_rule.fixtures.is_empty() && new_rule.fixtures.is_empty() {
            violations.push(meta_violation(
                config_path,
                &format!("rule_fixtures_removed:{}", old_rule.id),
                &format!("rule '{}' removed its paired fixtures", old_rule.id),
            ));
        }
    }
}

fn meta_violation(path: &str, fingerprint: &str, message: &str) -> ArchViolation {
    ArchViolation {
        rule_id: META_WEAKENED_RULE_ID.to_string(),
        mode: RuleMode::Blocking,
        path: path.to_string(),
        line: 1,
        fingerprint: format!("meta:{fingerprint}"),
        message: message.to_string(),
        baselined: false,
    }
}

fn resolve_base_ref(repo_root: &Path, source: &DiffSource) -> Option<String> {
    match source {
        DiffSource::Staged => Some("HEAD".to_string()),
        DiffSource::Base(git_ref) => run_git_trim(
            repo_root,
            &["merge-base", git_ref.as_str(), "HEAD"],
        )
        .or_else(|| Some(git_ref.clone())),
        DiffSource::Range(range) => {
            if let Some((left, right)) = range.split_once("...") {
                let r = if right.is_empty() { "HEAD" } else { right };
                run_git_trim(repo_root, &["merge-base", left, r])
                    .or_else(|| Some(left.to_string()))
            } else if let Some((left, _)) = range.split_once("..") {
                Some(left.to_string())
            } else {
                None
            }
        }
        DiffSource::DiffFile(_) => Some("HEAD".to_string()),
    }
}

fn git_show_file(repo_root: &Path, rev: &str, rel_path: &str) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["-c", "core.quotepath=false", "show", &format!("{rev}:{rel_path}")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn run_git_trim(repo_root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}
