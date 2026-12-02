use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::adapter::{
    AdapterInvocation, resolve_contained_path, run_check_adapter, run_graph_adapter,
};
use crate::graph::evaluate_graph_rule;
use crate::schema::{ArchRulesConfig, ArchViolation, RuleConfig, RuleKind};
use crate::universal::evaluate_universal_rule_on_tree;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureFailure {
    pub rule_id: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureVerificationReport {
    pub verified_rules: usize,
    pub failures: Vec<FixtureFailure>,
}

impl FixtureVerificationReport {
    pub fn is_ok(&self) -> bool {
        self.failures.is_empty()
    }
}

pub fn verify_all_rule_fixtures(
    repo_root: &Path,
    config: &ArchRulesConfig,
) -> FixtureVerificationReport {
    let mut verified_rules = 0usize;
    let mut failures = Vec::new();

    for rule in &config.rules {
        if !rule.enabled {
            continue;
        }
        if rule.fixtures.is_empty() && !rule.kind.requires_adapter() {
            continue;
        }
        if !rule.fixtures.is_complete() {
            failures.push(FixtureFailure {
                rule_id: rule.id.clone(),
                code: "invalid_rule_fixture".to_string(),
                message: "enabled rule requires both fixtures.positive and fixtures.negative"
                    .to_string(),
            });
            continue;
        }

        let pos_path = match resolve_contained_path(repo_root, &rule.fixtures.positive, None) {
            Ok(p) => p,
            Err(err) => {
                failures.push(FixtureFailure {
                    rule_id: rule.id.clone(),
                    code: "invalid_rule_fixture".to_string(),
                    message: format!("positive fixture invalid: {err}"),
                });
                continue;
            }
        };
        let neg_path = match resolve_contained_path(repo_root, &rule.fixtures.negative, None) {
            Ok(p) => p,
            Err(err) => {
                failures.push(FixtureFailure {
                    rule_id: rule.id.clone(),
                    code: "invalid_rule_fixture".to_string(),
                    message: format!("negative fixture invalid: {err}"),
                });
                continue;
            }
        };

        let pos_violations = match evaluate_rule_on_fixture(repo_root, rule, &pos_path) {
            Ok(v) => v,
            Err(err) => {
                failures.push(FixtureFailure {
                    rule_id: rule.id.clone(),
                    code: "invalid_rule_fixture".to_string(),
                    message: format!("positive fixture execution failed: {err}"),
                });
                continue;
            }
        };
        if !pos_violations.is_empty() {
            failures.push(FixtureFailure {
                rule_id: rule.id.clone(),
                code: "invalid_rule_fixture".to_string(),
                message: format!(
                    "positive fixture '{}' must produce 0 violations for '{}' (got {})",
                    rule.fixtures.positive,
                    rule.id,
                    pos_violations.len()
                ),
            });
            continue;
        }

        let neg_violations = match evaluate_rule_on_fixture(repo_root, rule, &neg_path) {
            Ok(v) => v,
            Err(err) => {
                failures.push(FixtureFailure {
                    rule_id: rule.id.clone(),
                    code: "invalid_rule_fixture".to_string(),
                    message: format!("negative fixture execution failed: {err}"),
                });
                continue;
            }
        };
        let matched = neg_violations.iter().any(|v| v.rule_id == rule.id);
        if !matched {
            failures.push(FixtureFailure {
                rule_id: rule.id.clone(),
                code: "invalid_rule_fixture".to_string(),
                message: format!(
                    "negative fixture '{}' must produce >= 1 violation matching rule '{}' (got 0)",
                    rule.fixtures.negative, rule.id
                ),
            });
            continue;
        }

        verified_rules += 1;
    }

    FixtureVerificationReport {
        verified_rules,
        failures,
    }
}

fn evaluate_rule_on_fixture(
    repo_root: &Path,
    rule: &RuleConfig,
    fixture_path: &Path,
) -> Result<Vec<ArchViolation>, String> {
    let target_dir = if fixture_path.is_dir() {
        fixture_path.to_path_buf()
    } else if fixture_path.is_file() {
        fixture_path
            .parent()
            .ok_or_else(|| format!("fixture '{}' has no parent dir", fixture_path.display()))?
            .to_path_buf()
    } else {
        return Err(format!(
            "fixture '{}' is neither file nor directory",
            fixture_path.display()
        ));
    };

    match rule.kind {
        RuleKind::GraphAdapter => {
            let payload = run_graph_adapter(&AdapterInvocation {
                repo_root,
                target_dir: &target_dir,
                rule_id: &rule.id,
                command: &rule.command,
                timeout_sec: rule.timeout_sec,
            })
            .map_err(|e| e.to_string())?;
            Ok(evaluate_graph_rule(rule, &payload))
        }
        RuleKind::CheckAdapter => {
            let payload = run_check_adapter(&AdapterInvocation {
                repo_root,
                target_dir: &target_dir,
                rule_id: &rule.id,
                command: &rule.command,
                timeout_sec: rule.timeout_sec,
            })
            .map_err(|e| e.to_string())?;
            let out: Vec<ArchViolation> = payload
                .violations
                .into_iter()
                .filter(|v| v.rule_id == rule.id)
                .map(|v| ArchViolation {
                    rule_id: v.rule_id,
                    mode: rule.mode,
                    path: v.path,
                    line: v.line,
                    fingerprint: v.fingerprint,
                    message: v.message,
                    baselined: false,
                    related_paths: Vec::new(),
                })
                .collect();
            Ok(out)
        }
        RuleKind::FrozenPath => {
            let mut fixture_rule = rule.clone();
            fixture_rule.exclude_globs.clear();
            Ok(evaluate_universal_rule_on_tree(
                &fixture_rule,
                &[],
                &target_dir,
            ))
        }
        RuleKind::SecretFileHygiene | RuleKind::DiffTokenRatchet => {
            let mut fixture_rule = rule.clone();
            fixture_rule.exclude_globs.clear();
            if fixture_path.is_file() {
                let file_name = fixture_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                fixture_rule.scope_globs = vec![file_name.to_string()];
                if rule.kind == RuleKind::DiffTokenRatchet {
                    let _ = fs::read_to_string(fixture_path)
                        .map_err(|e| format!("failed to read fixture: {e}"))?;
                }
            } else {
                fixture_rule.scope_globs.clear();
            }
            Ok(evaluate_universal_rule_on_tree(
                &fixture_rule,
                &[],
                &target_dir,
            ))
        }
    }
}
