use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use af_adr_lint::diff::{DiffSource, FileDiff, FileStatus};

use crate::baseline::{ArchBaseline, parse_baseline_json};
use crate::glob::normalize_posix_path;
use crate::schema::{ArchRulesConfig, ArchViolation, GraphPolicy, RuleMode};
use crate::toml_io::parse_rules_toml;

pub const META_WEAKENED_RULE_ID: &str = "ARCH-META-POLICY-WEAKENED";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaGuardError {
    pub code: &'static str,
    pub message: String,
}

impl MetaGuardError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for MetaGuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub struct MetaGuardInput<'a> {
    pub repo_root: &'a Path,
    pub config_rel_path: &'a str,
    pub diff_source: &'a DiffSource,
    pub file_diffs: &'a [FileDiff],
    pub current_config: &'a ArchRulesConfig,
    pub current_baseline: Option<&'a ArchBaseline>,
    pub allow_policy_update: bool,
}

pub fn check_meta_policy_weakening(
    input: &MetaGuardInput<'_>,
) -> Result<Vec<ArchViolation>, MetaGuardError> {
    let mut violations = Vec::new();
    let norm_config = normalize_posix_path(input.config_rel_path);
    let base_ref = resolve_base_ref(input.repo_root, input.diff_source)?;

    let old_cfg = if git_blob_exists(input.repo_root, &base_ref, &norm_config)? {
        let old_raw = git_show_file(input.repo_root, &base_ref, &norm_config)?;
        let parsed = parse_rules_toml(&old_raw).map_err(|err| {
            MetaGuardError::new(
                "meta_base_unresolved",
                format!("failed to parse base config '{base_ref}:{norm_config}': {err}"),
            )
        })?;
        Some(parsed)
    } else {
        None
    };

    if let Some(ref base_cfg) = old_cfg {
        compare_configs_for_weakening(
            &norm_config,
            base_cfg,
            input.current_config,
            &mut violations,
        );
    }

    let base_baseline_rel = old_cfg
        .as_ref()
        .map(|c| normalize_posix_path(&c.repo.baseline_file))
        .unwrap_or_else(|| normalize_posix_path(&input.current_config.repo.baseline_file));

    if git_blob_exists(input.repo_root, &base_ref, &base_baseline_rel)? {
        let old_bl_raw = git_show_file(input.repo_root, &base_ref, &base_baseline_rel)?;
        let old_bl = parse_baseline_json(&old_bl_raw).map_err(|err| {
            MetaGuardError::new(
                "meta_base_unresolved",
                format!("failed to parse base baseline '{base_ref}:{base_baseline_rel}': {err}"),
            )
        })?;
        if let Some(cur_bl) = input.current_baseline {
            let added = cur_bl.added_entries_compared_to(&old_bl);
            if !added.is_empty() {
                violations.push(meta_violation(
                    &base_baseline_rel,
                    &format!("baseline_expanded:{}", added.len()),
                    &format!(
                        "baseline expanded by {} new entry(s); baseline may only shrink monotonically",
                        added.len()
                    ),
                ));
            }
        }
    } else if let Some(cur_bl) = input.current_baseline
        && !cur_bl.entries.is_empty()
    {
        violations.push(meta_violation(
            &normalize_posix_path(&input.current_config.repo.baseline_file),
            &format!("baseline_expanded:{}", cur_bl.entries.len()),
            &format!(
                "base commit had no baseline file; introducing {} baseline entry(s) expands baseline debt",
                cur_bl.entries.len()
            ),
        ));
    }

    let protected_fixture_roots = collect_fixture_roots(old_cfg.as_ref(), input.current_config);

    for file_diff in input.file_diffs {
        let mut candidate_paths = BTreeSet::new();
        if let Some(old_p) = file_diff.old_path.as_deref() {
            candidate_paths.insert(normalize_posix_path(old_p));
        }
        if let Some(new_p) = file_diff.new_path.as_deref() {
            candidate_paths.insert(normalize_posix_path(new_p));
        }

        for path in candidate_paths {
            if path == norm_config && file_diff.status == FileStatus::Deleted {
                violations.push(meta_violation(
                    &path,
                    "config_deleted",
                    "deleting arch-rules.toml weakens architecture policy",
                ));
            }

            if !input.allow_policy_update && path.starts_with(".agent-flow/checks/") {
                violations.push(meta_violation(
                    &path,
                    &format!("adapter_modified:{path}"),
                    &format!(
                        "modifying, adding, renaming, or deleting project adapter '{path}' requires explicit human policy approval"
                    ),
                ));
            }

            if !input.allow_policy_update
                && (path == "server-rs/crates/af-arch-lint/src/agy_terms"
                    || path.starts_with("server-rs/crates/af-arch-lint/src/agy_terms/"))
            {
                violations.push(meta_violation(
                    &path,
                    &format!("agy_terms_modified:{path}"),
                    &format!(
                        "modifying, adding, renaming, or deleting built-in agy_terms policy checker '{path}' requires explicit human policy approval"
                    ),
                ));
            }

            if !input.allow_policy_update
                && is_protected_fixture_path(&path, &protected_fixture_roots)
            {
                violations.push(meta_violation(
                    &path,
                    &format!("fixture_modified:{path}"),
                    &format!(
                        "modifying, adding, renaming, or deleting rule fixture '{path}' requires explicit human policy approval"
                    ),
                ));
            }
        }
    }

    violations.sort();
    violations.dedup();
    Ok(violations)
}

pub fn compare_configs_for_weakening(
    config_path: &str,
    old_cfg: &ArchRulesConfig,
    new_cfg: &ArchRulesConfig,
    violations: &mut Vec<ArchViolation>,
) {
    let old_bl = normalize_posix_path(&old_cfg.repo.baseline_file);
    let new_bl = normalize_posix_path(&new_cfg.repo.baseline_file);
    if old_bl != new_bl {
        violations.push(meta_violation(
            config_path,
            &format!("baseline_file_changed:{old_bl}->{new_bl}"),
            &format!(
                "changing repo.baseline_file from '{old_bl}' to '{new_bl}' can bypass baseline monotonicity"
            ),
        ));
    }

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

    let new_by_id: BTreeMap<&str, _> = new_cfg.rules.iter().map(|r| (r.id.as_str(), r)).collect();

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

        if new_rule.kind != old_rule.kind {
            violations.push(meta_violation(
                config_path,
                &format!(
                    "kind_changed:{}:{}->{}",
                    old_rule.id,
                    old_rule.kind.as_str(),
                    new_rule.kind.as_str()
                ),
                &format!(
                    "rule '{}' kind changed from '{}' to '{}'",
                    old_rule.id,
                    old_rule.kind.as_str(),
                    new_rule.kind.as_str()
                ),
            ));
        }

        if new_rule.graph_policy != old_rule.graph_policy {
            violations.push(meta_violation(
                config_path,
                &format!("graph_policy_changed:{}", old_rule.id),
                &format!("rule '{}' changed graph_policy", old_rule.id),
            ));
        }

        if old_rule.command != new_rule.command {
            violations.push(meta_violation(
                config_path,
                &format!("adapter_command_changed:{}", old_rule.id),
                &format!("rule '{}' modified its adapter command", old_rule.id),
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

        let old_excludes: BTreeSet<&str> =
            old_rule.exclude_globs.iter().map(String::as_str).collect();
        for glob in &new_rule.exclude_globs {
            if !old_excludes.contains(glob.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("rule_exclude_added:{}:{glob}", old_rule.id),
                    &format!("rule '{}' widened exclude_globs with '{glob}'", old_rule.id),
                ));
            }
        }

        if old_rule.scope_globs.is_empty() && !new_rule.scope_globs.is_empty() {
            violations.push(meta_violation(
                config_path,
                &format!("scope_globs_narrowed:{}", old_rule.id),
                &format!(
                    "rule '{}' narrowed scope_globs from whole repository to a subset",
                    old_rule.id
                ),
            ));
        } else {
            let new_scopes: BTreeSet<&str> =
                new_rule.scope_globs.iter().map(String::as_str).collect();
            for glob in &old_rule.scope_globs {
                if !new_scopes.contains(glob.as_str()) {
                    violations.push(meta_violation(
                        config_path,
                        &format!("scope_globs_narrowed:{}:{glob}", old_rule.id),
                        &format!("rule '{}' removed '{glob}' from scope_globs", old_rule.id),
                    ));
                }
            }
        }

        let new_tokens: BTreeSet<&str> = new_rule.tokens.iter().map(String::as_str).collect();
        for tok in &old_rule.tokens {
            if !new_tokens.contains(tok.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("tokens_removed:{}:{tok}", old_rule.id),
                    &format!("rule '{}' removed forbidden token '{tok}'", old_rule.id),
                ));
            }
        }

        if !old_rule.net_delta && new_rule.net_delta {
            violations.push(meta_violation(
                config_path,
                &format!("net_delta_weakened:{}", old_rule.id),
                &format!(
                    "rule '{}' weakened net_delta from false to true",
                    old_rule.id
                ),
            ));
        }

        let new_from: BTreeSet<&str> = new_rule.from_modules.iter().map(String::as_str).collect();
        for m in &old_rule.from_modules {
            if !new_from.contains(m.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("from_modules_narrowed:{}:{m}", old_rule.id),
                    &format!("rule '{}' removed '{m}' from from_modules", old_rule.id),
                ));
            }
        }

        let new_deny: BTreeSet<&str> = new_rule.deny_targets.iter().map(String::as_str).collect();
        for m in &old_rule.deny_targets {
            if !new_deny.contains(m.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("deny_targets_narrowed:{}:{m}", old_rule.id),
                    &format!("rule '{}' removed '{m}' from deny_targets", old_rule.id),
                ));
            }
        }

        let old_entries: BTreeSet<&str> = old_rule
            .allowed_entries
            .iter()
            .map(String::as_str)
            .collect();
        for entry in &new_rule.allowed_entries {
            if !old_entries.contains(entry.as_str()) {
                violations.push(meta_violation(
                    config_path,
                    &format!("allowed_entries_widened:{}:{entry}", old_rule.id),
                    &format!(
                        "rule '{}' widened allowed_entries with '{entry}'",
                        old_rule.id
                    ),
                ));
            }
        }

        if old_rule.fixtures != new_rule.fixtures {
            violations.push(meta_violation(
                config_path,
                &format!("rule_fixtures_changed:{}", old_rule.id),
                &format!(
                    "rule '{}' modified or removed its paired fixtures",
                    old_rule.id
                ),
            ));
        }
    }
}

fn collect_fixture_roots(
    old_cfg: Option<&ArchRulesConfig>,
    new_cfg: &ArchRulesConfig,
) -> Vec<String> {
    let mut roots = BTreeSet::new();
    roots.insert(".agent-flow/fixtures".to_string());
    for cfg in old_cfg.into_iter().chain(std::iter::once(new_cfg)) {
        for rule in &cfg.rules {
            if !rule.fixtures.positive.trim().is_empty() {
                roots.insert(normalize_posix_path(&rule.fixtures.positive));
            }
            if !rule.fixtures.negative.trim().is_empty() {
                roots.insert(normalize_posix_path(&rule.fixtures.negative));
            }
        }
    }
    roots.into_iter().collect()
}

fn is_protected_fixture_path(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        path == root.as_str()
            || path
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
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
        related_paths: Vec::new(),
    }
}

fn resolve_base_ref(repo_root: &Path, source: &DiffSource) -> Result<String, MetaGuardError> {
    match source {
        DiffSource::Staged => verify_commit_ref(repo_root, "HEAD"),
        DiffSource::Base(git_ref) => {
            let merge_base =
                run_git_trim(repo_root, &["merge-base", "--", git_ref.as_str(), "HEAD"])
                    .or_else(|| run_git_trim(repo_root, &["merge-base", git_ref.as_str(), "HEAD"]));
            let candidate = merge_base.ok_or_else(|| {
                MetaGuardError::new(
                    "meta_base_unresolved",
                    format!("failed to resolve merge-base for --base '{git_ref}'"),
                )
            })?;
            verify_commit_ref(repo_root, &candidate)
        }
        DiffSource::Range(range) => {
            if let Some((left, right)) = range.split_once("...") {
                if left.is_empty() {
                    return Err(MetaGuardError::new(
                        "meta_base_unresolved",
                        format!("--diff range '{range}' has empty base side"),
                    ));
                }
                let r = if right.is_empty() { "HEAD" } else { right };
                let mb = run_git_trim(repo_root, &["merge-base", left, r]).ok_or_else(|| {
                    MetaGuardError::new(
                        "meta_base_unresolved",
                        format!("failed to resolve merge-base for --diff '{range}'"),
                    )
                })?;
                verify_commit_ref(repo_root, &mb)
            } else if let Some((left, _)) = range.split_once("..") {
                if left.is_empty() {
                    return Err(MetaGuardError::new(
                        "meta_base_unresolved",
                        format!("--diff range '{range}' has empty base side"),
                    ));
                }
                verify_commit_ref(repo_root, left)
            } else {
                Err(MetaGuardError::new(
                    "meta_base_unresolved",
                    format!("--diff '{range}' must specify a base..head or base...head range"),
                ))
            }
        }
        DiffSource::DiffFile(_) => Err(MetaGuardError::new(
            "meta_base_unresolved",
            "--diff-file cannot prove base commit state for meta-policy guard; use --base or --diff <base..head>",
        )),
    }
}

fn verify_commit_ref(repo_root: &Path, git_ref: &str) -> Result<String, MetaGuardError> {
    if git_ref.starts_with('-') || git_ref.contains('\0') {
        return Err(MetaGuardError::new(
            "meta_base_unresolved",
            format!("invalid git base ref '{git_ref}'"),
        ));
    }
    let spec = format!("{git_ref}^{{commit}}");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "rev-parse",
            "--verify",
            "--end-of-options",
            &spec,
        ])
        .output()
        .map_err(|err| {
            MetaGuardError::new(
                "meta_base_unresolved",
                format!("failed to invoke git rev-parse: {err}"),
            )
        })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(MetaGuardError::new(
            "meta_base_unresolved",
            format!(
                "unable to resolve base commit '{git_ref}': {}",
                stderr.trim()
            ),
        ));
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.is_empty() {
        return Err(MetaGuardError::new(
            "meta_base_unresolved",
            format!("git rev-parse returned empty SHA for '{git_ref}'"),
        ));
    }
    Ok(sha)
}

fn git_blob_exists(repo_root: &Path, rev: &str, rel_path: &str) -> Result<bool, MetaGuardError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "cat-file",
            "-e",
            &format!("{rev}:{rel_path}"),
        ])
        .output()
        .map_err(|err| {
            MetaGuardError::new(
                "meta_base_unresolved",
                format!("failed to invoke git cat-file: {err}"),
            )
        })?;
    if out.status.success() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&out.stderr).to_ascii_lowercase();
    if stderr.contains("not a git repository") || stderr.contains("bad object") {
        return Err(MetaGuardError::new(
            "meta_base_unresolved",
            format!(
                "git cat-file failed for '{rev}:{rel_path}': {}",
                stderr.trim()
            ),
        ));
    }
    Ok(false)
}

fn git_show_file(repo_root: &Path, rev: &str, rel_path: &str) -> Result<String, MetaGuardError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "show",
            &format!("{rev}:{rel_path}"),
        ])
        .output()
        .map_err(|err| {
            MetaGuardError::new(
                "meta_base_unresolved",
                format!("failed to invoke git show: {err}"),
            )
        })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(MetaGuardError::new(
            "meta_base_unresolved",
            format!("git show '{rev}:{rel_path}' failed: {}", stderr.trim()),
        ));
    }
    String::from_utf8(out.stdout).map_err(|err| {
        MetaGuardError::new(
            "meta_base_unresolved",
            format!("base file '{rev}:{rel_path}' is not valid UTF-8: {err}"),
        )
    })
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
