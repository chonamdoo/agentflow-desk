use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use af_adr_lint::diff::{
    DiffSource, FileDiff, load_diff_text, load_file_content, parse_unified_diff,
};
use serde::{Deserialize, Serialize};

use crate::adapter::{
    AdapterInvocation, CheckPayload, deterministic_violation_fingerprint, resolve_contained_path,
    resolve_contained_write_path, run_check_adapter, run_graph_adapter,
};
use crate::agy_terms::{AgyCheckMode, run_agy_terms_check};
use crate::baseline::load_baseline;
use crate::fixtures::{FixtureVerificationReport, verify_all_rule_fixtures};
use crate::glob::normalize_posix_path;
use crate::graph::evaluate_graph_rule;
use crate::meta_guard::{MetaGuardInput, check_meta_policy_weakening};
use crate::schema::{
    ArchRulesConfig, ArchViolation, RuleConfig, RuleKind, RuleMode, validate_config,
};
use crate::toml_io::parse_rules_toml;
use crate::universal::{
    evaluate_universal_rule_on_diff, evaluate_universal_rule_on_tree, is_excluded,
};

#[derive(Debug, Clone)]
pub struct CheckOptions {
    pub repo_root: PathBuf,
    pub config_path: PathBuf,
    pub diff_source: Option<DiffSource>,
    pub allow_policy_update: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub schema_version: String,
    pub exit_code: i32,
    pub policy_update_allowed: bool,
    pub fixture_verification: FixtureVerificationReport,
    pub blocking_count: usize,
    pub shadow_count: usize,
    pub baselined_count: usize,
    pub violations: Vec<ArchViolation>,
}

#[derive(Debug, Clone)]
pub struct CheckFailClosedError {
    pub code: &'static str,
    pub message: String,
}

impl CheckFailClosedError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CheckFailClosedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub fn run_check(options: &CheckOptions) -> Result<CheckReport, CheckFailClosedError> {
    let (config_canon, config_rel) =
        resolve_contained_config_path(&options.repo_root, &options.config_path)?;

    let raw_toml = fs::read_to_string(&config_canon).map_err(|err| {
        CheckFailClosedError::new(
            "config_read_failed",
            format!("failed to read {}: {err}", config_canon.display()),
        )
    })?;
    let config = parse_rules_toml(&raw_toml)
        .map_err(|err| CheckFailClosedError::new("invalid_config", err))?;
    validate_config(&config).map_err(|err| CheckFailClosedError::new(err.code, err.message))?;

    let baseline_path = resolve_contained_baseline_path(&options.repo_root, &config)?;
    let baseline = if baseline_path.is_file() {
        Some(
            load_baseline(&baseline_path)
                .map_err(|err| CheckFailClosedError::new("invalid_baseline", err))?,
        )
    } else {
        None
    };

    let fixture_report = verify_all_rule_fixtures(&options.repo_root, &config);
    if !fixture_report.is_ok() {
        let details = fixture_report
            .failures
            .iter()
            .map(|f| format!("[{}] {}", f.rule_id, f.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(CheckFailClosedError::new("invalid_rule_fixture", details));
    }

    let file_diffs = match &options.diff_source {
        Some(source) => {
            let text = load_diff_text(&options.repo_root, source)
                .map_err(|err| CheckFailClosedError::new("diff_load_failed", err))?;
            Some(parse_unified_diff(&text))
        }
        None => None,
    };

    let mut all_violations = Vec::new();

    if let (Some(source), Some(diffs)) = (&options.diff_source, &file_diffs) {
        let meta_violations = check_meta_policy_weakening(&MetaGuardInput {
            repo_root: &options.repo_root,
            config_rel_path: &config_rel,
            diff_source: source,
            file_diffs: diffs,
            current_config: &config,
            current_baseline: baseline.as_ref(),
            allow_policy_update: options.allow_policy_update,
        })
        .map_err(|err| CheckFailClosedError::new(err.code, err.message))?;
        all_violations.extend(meta_violations);
    }

    let diff_added_lines_by_file = build_added_lines_map(file_diffs.as_deref());

    let raw_rule_violations = evaluate_all_rules(
        &options.repo_root,
        &config,
        options.diff_source.as_ref(),
        file_diffs.as_deref(),
        &diff_added_lines_by_file,
    )?;

    for mut v in raw_rule_violations {
        if let Some(ref bl) = baseline
            && bl.contains_violation(&v)
        {
            v.baselined = true;
        }
        all_violations.push(v);
    }

    all_violations.sort();
    all_violations.dedup();

    let blocking_count = all_violations
        .iter()
        .filter(|v| !v.baselined && v.mode != RuleMode::Shadow)
        .count();
    let shadow_count = all_violations
        .iter()
        .filter(|v| !v.baselined && v.mode == RuleMode::Shadow)
        .count();
    let baselined_count = all_violations.iter().filter(|v| v.baselined).count();
    let exit_code = if blocking_count > 0 { 1 } else { 0 };

    Ok(CheckReport {
        schema_version: "af-arch-check-report/1".to_string(),
        exit_code,
        policy_update_allowed: options.allow_policy_update,
        fixture_verification: fixture_report,
        blocking_count,
        shadow_count,
        baselined_count,
        violations: all_violations,
    })
}

pub fn collect_active_full_violations(
    repo_root: &Path,
    config: &ArchRulesConfig,
) -> Result<Vec<ArchViolation>, CheckFailClosedError> {
    let empty_added = BTreeMap::new();
    evaluate_all_rules(repo_root, config, None, None, &empty_added)
}

fn evaluate_all_rules(
    repo_root: &Path,
    config: &ArchRulesConfig,
    diff_source: Option<&DiffSource>,
    file_diffs: Option<&[FileDiff]>,
    diff_added_lines: &BTreeMap<String, BTreeSet<usize>>,
) -> Result<Vec<ArchViolation>, CheckFailClosedError> {
    let mut violations = Vec::new();
    let mut graph_cache: BTreeMap<Vec<String>, crate::adapter::GraphPayload> = BTreeMap::new();

    for rule in &config.rules {
        if !rule.enabled {
            continue;
        }
        match rule.kind {
            RuleKind::SecretFileHygiene | RuleKind::FrozenPath | RuleKind::DiffTokenRatchet => {
                if let (Some(source), Some(diffs)) = (diff_source, file_diffs) {
                    let found = evaluate_universal_rule_on_diff(
                        rule,
                        &config.repo.exclude_globs,
                        diffs,
                        &|fd| load_file_content(repo_root, source, fd),
                    );
                    violations.extend(found);
                } else {
                    let found = evaluate_universal_rule_on_tree(
                        rule,
                        &config.repo.exclude_globs,
                        repo_root,
                    );
                    violations.extend(found);
                }
            }
            RuleKind::GraphAdapter => {
                let payload = if let Some(cached) = graph_cache.get(&rule.command) {
                    cached.clone()
                } else {
                    let fetched = run_graph_adapter(&AdapterInvocation {
                        repo_root,
                        target_dir: repo_root,
                        rule_id: &rule.id,
                        command: &rule.command,
                        timeout_sec: rule.timeout_sec,
                    })
                    .map_err(|err| CheckFailClosedError::new(err.code, err.message))?;
                    graph_cache.insert(rule.command.clone(), fetched.clone());
                    fetched
                };
                let found = evaluate_graph_rule(rule, &payload);
                for v in found {
                    if is_excluded(&v.path, &config.repo.exclude_globs, &rule.exclude_globs) {
                        continue;
                    }
                    if rule.mode == RuleMode::RatchetDiff
                        && diff_source.is_some()
                        && !graph_violation_touches_diff(&v, diff_added_lines)
                    {
                        continue;
                    }
                    violations.push(v);
                }
            }
            RuleKind::CheckAdapter | RuleKind::AgyTerms => {
                let payload = if rule.kind == RuleKind::CheckAdapter {
                    run_check_adapter(&AdapterInvocation {
                        repo_root,
                        target_dir: repo_root,
                        rule_id: &rule.id,
                        command: &rule.command,
                        timeout_sec: rule.timeout_sec,
                    })
                    .map_err(|err| CheckFailClosedError::new(err.code, err.message))?
                } else {
                    let mode = AgyCheckMode::from_rule_id(&rule.id)
                        .map_err(|err| CheckFailClosedError::new("invalid_rule_id", err))?;
                    run_agy_terms_check(repo_root, &rule.id, mode)
                        .map_err(|err| CheckFailClosedError::new("agy_terms_failed", err))?
                };
                for v in check_payload_to_violations(rule, payload) {
                    if is_excluded(&v.path, &config.repo.exclude_globs, &rule.exclude_globs) {
                        continue;
                    }
                    if rule.mode == RuleMode::RatchetDiff
                        && diff_source.is_some()
                        && !check_violation_touches_diff(&v, diff_added_lines)
                    {
                        continue;
                    }
                    violations.push(v);
                }
            }
        }
    }

    Ok(violations)
}

pub(crate) fn check_payload_to_violations(
    rule: &RuleConfig,
    payload: CheckPayload,
) -> Vec<ArchViolation> {
    payload
        .violations
        .into_iter()
        .filter(|v| v.rule_id == rule.id)
        .map(|raw_v| {
            let path = normalize_posix_path(&raw_v.path);
            let line = raw_v.line.max(1);
            let fingerprint = if raw_v.fingerprint.trim().is_empty() {
                deterministic_violation_fingerprint(&raw_v.rule_id, &path, &raw_v.message)
            } else {
                raw_v.fingerprint
            };
            ArchViolation {
                rule_id: raw_v.rule_id,
                mode: rule.mode,
                path,
                line,
                fingerprint,
                message: raw_v.message,
                baselined: false,
                related_paths: Vec::new(),
            }
        })
        .collect()
}

fn build_added_lines_map(file_diffs: Option<&[FileDiff]>) -> BTreeMap<String, BTreeSet<usize>> {
    let mut map = BTreeMap::new();
    let Some(diffs) = file_diffs else {
        return map;
    };
    for fd in diffs {
        if let Some(path) = fd.new_path.as_deref() {
            map.insert(normalize_posix_path(path), fd.added_line_numbers());
        }
    }
    map
}

fn graph_violation_touches_diff(
    v: &ArchViolation,
    added_by_file: &BTreeMap<String, BTreeSet<usize>>,
) -> bool {
    let primary = normalize_posix_path(&v.path);
    if added_by_file.contains_key(&primary) {
        return true;
    }
    v.related_paths
        .iter()
        .any(|p| added_by_file.contains_key(&normalize_posix_path(p)))
}

fn check_violation_touches_diff(
    v: &ArchViolation,
    added_by_file: &BTreeMap<String, BTreeSet<usize>>,
) -> bool {
    let norm = normalize_posix_path(&v.path);
    let Some(lines) = added_by_file.get(&norm) else {
        return false;
    };
    lines.is_empty() || lines.contains(&v.line)
}

pub fn resolve_contained_baseline_path(
    repo_root: &Path,
    config: &ArchRulesConfig,
) -> Result<PathBuf, CheckFailClosedError> {
    let raw = Path::new(&config.repo.baseline_file);
    if raw.is_absolute() {
        return Err(CheckFailClosedError::new(
            "path_not_contained",
            format!(
                "repo.baseline_file '{}' must be repo-relative",
                config.repo.baseline_file
            ),
        ));
    }
    resolve_contained_write_path(repo_root, raw)
        .map_err(|err| CheckFailClosedError::new(err.code, err.message))
}

fn resolve_contained_config_path(
    repo_root: &Path,
    config_path: &Path,
) -> Result<(PathBuf, String), CheckFailClosedError> {
    let root_canon = fs::canonicalize(repo_root).map_err(|err| {
        CheckFailClosedError::new(
            "invalid_repo_root",
            format!("failed to canonicalize repo root: {err}"),
        )
    })?;
    let rel_str = if config_path.is_absolute() {
        let stripped = config_path
            .strip_prefix(&root_canon)
            .or_else(|_| config_path.strip_prefix(repo_root))
            .map_err(|_| {
                CheckFailClosedError::new(
                    "config_outside_repo",
                    format!(
                        "config '{}' must reside inside repo root '{}'",
                        config_path.display(),
                        root_canon.display()
                    ),
                )
            })?;
        normalize_posix_path(&stripped.to_string_lossy())
    } else if let Ok(stripped) = config_path.strip_prefix(repo_root) {
        normalize_posix_path(&stripped.to_string_lossy())
    } else if let Ok(cfg_canon) = fs::canonicalize(config_path) {
        let stripped = cfg_canon.strip_prefix(&root_canon).map_err(|_| {
            CheckFailClosedError::new(
                "config_outside_repo",
                format!(
                    "config '{}' must reside inside repo root '{}'",
                    config_path.display(),
                    root_canon.display()
                ),
            )
        })?;
        normalize_posix_path(&stripped.to_string_lossy())
    } else {
        normalize_posix_path(&config_path.to_string_lossy())
    };
    let canon = resolve_contained_path(repo_root, &rel_str, None).map_err(|err| {
        let code = if err.code == "path_not_contained" {
            "config_outside_repo"
        } else {
            err.code
        };
        CheckFailClosedError::new(code, err.message)
    })?;
    Ok((canon, rel_str))
}
