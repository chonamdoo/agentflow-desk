use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_adr_lint::diff::{
    DiffSource, FileDiff, load_diff_text, load_file_content, parse_unified_diff,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::adapter::{
    AdapterInvocation, CheckPayload, MAX_CONCURRENT_ADAPTERS, map_concurrently,
    parse_check_payload, parse_graph_payload, resolve_contained_path, resolve_contained_write_path,
    run_contained_adapter,
};
use crate::agy_terms::{AgyCheckMode, run_agy_terms_checks_batch_bounded};
use crate::baseline::load_baseline;
use crate::fixtures::{FixtureVerificationReport, verify_all_rule_fixtures};
use crate::glob::normalize_posix_path;
use crate::graph::evaluate_graph_rule;
use crate::meta_guard::{MetaGuardInput, check_meta_policy_weakening};
use crate::schema::{
    ArchRulesConfig, ArchViolation, CHECKS_DIR_PREFIX, MAX_ADAPTER_TIMEOUT_SEC, RuleConfig,
    RuleKind, RuleMode, validate_config,
};
use crate::toml_io::parse_rules_toml;
use crate::universal::{
    evaluate_universal_rule_on_diff, evaluate_universal_rule_on_tree_cached, is_excluded,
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

const AGY_CRED_WRAPPER_SHA256: &str =
    "c7c82590bd5f220d4bdf7f2817ba400e2649430defcac5b2aa9c0e9da1571714";
const AGY_ARGV_WRAPPER_SHA256: &str =
    "b6cecc36f3c792b9d6eab61ec746ac3770ae74ebeb8355b22757e9241e5bfab4";

fn agy_batch_mode(repo_root: &Path, command: &[String]) -> Option<AgyCheckMode> {
    if command.len() != 3 || command[1] != "--mode" {
        return None;
    }
    let (group, expected_sha) = match command[0].as_str() {
        ".agent-flow/checks/agy-no-credential-io.sh" => ("credential", AGY_CRED_WRAPPER_SHA256),
        ".agent-flow/checks/agy-argv-allowlist.sh" => ("argv", AGY_ARGV_WRAPPER_SHA256),
        _ => return None,
    };
    let mode = AgyCheckMode::parse(&command[2], Some(group)).ok()?;
    let script_path =
        resolve_contained_path(repo_root, &command[0], Some(CHECKS_DIR_PREFIX)).ok()?;
    let meta = fs::symlink_metadata(&script_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    if (meta.permissions().mode() & 0o111) == 0 {
        return None;
    }
    let script_bytes = fs::read(&script_path).ok()?;
    let digest = format!("{:x}", Sha256::digest(&script_bytes));
    if digest != expected_sha {
        return None;
    }
    Some(mode)
}

fn evaluate_all_rules(
    repo_root: &Path,
    config: &ArchRulesConfig,
    diff_source: Option<&DiffSource>,
    file_diffs: Option<&[FileDiff]>,
    diff_added_lines: &BTreeMap<String, BTreeSet<usize>>,
) -> Result<Vec<ArchViolation>, CheckFailClosedError> {
    let mut graph_commands = BTreeSet::new();
    let mut agy_batch_specs: Vec<(&str, AgyCheckMode)> = Vec::new();
    let mut agy_min_timeout_sec: Option<u64> = None;
    let planned: Vec<(&RuleConfig, bool, Option<usize>)> = config
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .map(|rule| match rule.kind {
            RuleKind::CheckAdapter => {
                if let Some(mode) = agy_batch_mode(repo_root, &rule.command) {
                    let slot = agy_batch_specs.len();
                    agy_batch_specs.push((rule.id.as_str(), mode));
                    agy_min_timeout_sec = Some(
                        agy_min_timeout_sec
                            .map_or(rule.timeout_sec, |cur| cur.min(rule.timeout_sec)),
                    );
                    (rule, false, Some(slot))
                } else {
                    (rule, true, None)
                }
            }
            RuleKind::GraphAdapter => (rule, graph_commands.insert(&rule.command), None),
            RuleKind::SecretFileHygiene | RuleKind::FrozenPath | RuleKind::DiffTokenRatchet => {
                (rule, false, None)
            }
        })
        .collect();

    let (outputs, agy_batch_results): (Vec<_>, Result<Vec<CheckPayload>, String>) =
        std::thread::scope(|scope| {
            let batch_handle = (!agy_batch_specs.is_empty()).then(|| {
                let batch_rules = agy_batch_specs.clone();
                let timeout = Duration::from_secs(
                    agy_min_timeout_sec
                        .unwrap_or(MAX_ADAPTER_TIMEOUT_SEC)
                        .clamp(1, MAX_ADAPTER_TIMEOUT_SEC),
                );
                scope.spawn(move || {
                    run_agy_terms_checks_batch_bounded(
                        repo_root,
                        &batch_rules,
                        MAX_CONCURRENT_ADAPTERS,
                        Some(timeout),
                    )
                })
            });
            let outputs = map_concurrently(&planned, |&(rule, starts_adapter, _)| {
                starts_adapter.then(|| {
                    run_contained_adapter(&AdapterInvocation {
                        repo_root,
                        target_dir: repo_root,
                        rule_id: &rule.id,
                        command: &rule.command,
                        timeout_sec: rule.timeout_sec,
                    })
                })
            });
            let batch = match batch_handle {
                Some(h) => h
                    .join()
                    .unwrap_or_else(|_| Err("agy batch worker panicked".to_string())),
                None => Ok(Vec::new()),
            };
            (outputs, batch)
        });
    let agy_payloads: Vec<CheckPayload> = agy_batch_results.map_err(|err| {
        if err.starts_with("adapter_timeout:") {
            CheckFailClosedError::new("adapter_timeout", err)
        } else {
            CheckFailClosedError::new("adapter_exit_nonzero", err)
        }
    })?;

    let mut violations = Vec::new();
    let mut graph_cache: BTreeMap<Vec<String>, crate::adapter::GraphPayload> = BTreeMap::new();
    let mut line_cache = BTreeMap::new();

    for ((rule, _, agy_slot), output) in planned.into_iter().zip(outputs) {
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
                    let found = evaluate_universal_rule_on_tree_cached(
                        rule,
                        &config.repo.exclude_globs,
                        repo_root,
                        &mut line_cache,
                    );
                    violations.extend(found);
                }
            }
            RuleKind::GraphAdapter => {
                if let Some(output) = output {
                    let payload = output
                        .and_then(|stdout| parse_graph_payload(&stdout))
                        .map_err(|err| CheckFailClosedError::new(err.code, err.message))?;
                    graph_cache.insert(rule.command.clone(), payload);
                }
                let payload = graph_cache
                    .get(&rule.command)
                    .ok_or_else(|| adapter_not_run(rule))?;
                let found = evaluate_graph_rule(rule, payload);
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
            RuleKind::CheckAdapter => {
                let payload = if let Some(slot) = agy_slot {
                    agy_payloads
                        .get(slot)
                        .cloned()
                        .ok_or_else(|| adapter_not_run(rule))?
                } else {
                    output
                        .ok_or_else(|| adapter_not_run(rule))?
                        .and_then(|stdout| parse_check_payload(&stdout))
                        .map_err(|err| CheckFailClosedError::new(err.code, err.message))?
                };
                for raw_v in payload.violations {
                    if raw_v.rule_id != rule.id {
                        continue;
                    }
                    if is_excluded(&raw_v.path, &config.repo.exclude_globs, &rule.exclude_globs) {
                        continue;
                    }
                    let v = ArchViolation {
                        rule_id: raw_v.rule_id,
                        mode: rule.mode,
                        path: raw_v.path,
                        line: raw_v.line,
                        fingerprint: raw_v.fingerprint,
                        message: raw_v.message,
                        baselined: false,
                        related_paths: Vec::new(),
                    };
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

fn adapter_not_run(rule: &RuleConfig) -> CheckFailClosedError {
    CheckFailClosedError::new(
        "adapter_not_run",
        format!("rule '{}' has no adapter result", rule.id),
    )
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
