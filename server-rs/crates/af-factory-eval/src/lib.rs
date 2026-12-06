#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use af_factory_core::{
    EventRecord, FactoryMetrics, ItemCostRecord, MergedCommit, MetricsExtras, RevertCommit,
    compute_metrics_with_extras, shas_match,
};
use serde::{Deserialize, Serialize};

pub const LIVE_EVAL_MAX_CASES_CAP: u32 = 20;
pub const LIVE_EVAL_MAX_USD_CAP: f64 = 25.0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenTestsSummary {
    pub passed: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalFixture {
    pub name: String,
    pub events: Vec<EventRecord>,
    pub merged: Vec<MergedCommit>,
    pub reverts: Vec<RevertCommit>,
    pub costs: Vec<ItemCostRecord>,
    #[serde(default)]
    pub resolved_inbox_items: u64,
    pub hidden_tests: HiddenTestsSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HiddenTestsReport {
    pub passed: u64,
    pub total: u64,
    pub pass_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioScore {
    pub name: String,
    pub file: String,
    pub hidden_tests_passed: u64,
    pub hidden_tests_total: u64,
    pub hidden_test_pass_rate: f64,
    pub metrics: FactoryMetrics,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalScoreReport {
    pub fixture_dir: String,
    pub scenarios_count: usize,
    pub hidden_tests: HiddenTestsReport,
    pub metrics: FactoryMetrics,
    pub scenarios: Vec<ScenarioScore>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveRunArgs {
    pub live: bool,
    pub max_cases: u32,
    pub max_usd: f64,
    pub fixtures_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn is_ci_env(ci_env: Option<&str>) -> bool {
    ci_env.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

pub fn is_ci_or_gha_env(ci_env: Option<&str>, github_actions_env: Option<&str>) -> bool {
    is_ci_env(ci_env) || is_ci_env(github_actions_env)
}

fn validate_fixture(fixture: &EvalFixture, file_name: &str) -> Result<(), String> {
    if fixture.name.trim().is_empty() {
        return Err(format!("{file_name}: fixture name must not be empty"));
    }
    if fixture.hidden_tests.total == 0 {
        return Err(format!(
            "{file_name}: hidden_tests.total must be greater than zero"
        ));
    }
    if fixture.hidden_tests.passed > fixture.hidden_tests.total {
        return Err(format!(
            "{file_name}: hidden_tests.passed ({}) exceeds hidden_tests.total ({})",
            fixture.hidden_tests.passed, fixture.hidden_tests.total
        ));
    }
    for ev in &fixture.events {
        if ev.item_id.trim().is_empty() {
            return Err(format!("{file_name}: event item_id must not be empty"));
        }
    }
    for m in &fixture.merged {
        if m.item_id.trim().is_empty() || m.merge_sha.trim().is_empty() {
            return Err(format!(
                "{file_name}: merged entry requires non-empty item_id and merge_sha"
            ));
        }
    }
    for rev in &fixture.reverts {
        if rev.reverted_sha.trim().is_empty() {
            return Err(format!(
                "{file_name}: revert entry requires non-empty reverted_sha"
            ));
        }
    }
    for cost in &fixture.costs {
        if cost.item_id.trim().is_empty() {
            return Err(format!("{file_name}: cost item_id must not be empty"));
        }
        if !cost.cost_usd.is_finite() || cost.cost_usd < 0.0 {
            return Err(format!(
                "{file_name}: cost_usd must be finite and non-negative"
            ));
        }
    }
    Ok(())
}

pub fn score_fixture_dir(dir: &Path) -> Result<EvalScoreReport, String> {
    if !dir.is_dir() {
        return Err(format!(
            "fixture directory does not exist or is not a directory: {}",
            dir.display()
        ));
    }
    let entries = fs::read_dir(dir)
        .map_err(|err| format!("failed to read fixture directory {}: {err}", dir.display()))?;
    let mut json_paths: Vec<PathBuf> = Vec::new();
    for entry_res in entries {
        let entry = entry_res
            .map_err(|err| format!("failed to read directory entry in {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            json_paths.push(path);
        }
    }
    json_paths.sort();
    if json_paths.is_empty() {
        return Err(format!(
            "fixture directory contains no .json scenarios: {}",
            dir.display()
        ));
    }

    let mut all_events: Vec<EventRecord> = Vec::new();
    let mut all_merged: Vec<MergedCommit> = Vec::new();
    let mut all_reverts: Vec<RevertCommit> = Vec::new();
    let mut all_costs: Vec<ItemCostRecord> = Vec::new();
    let mut seen_items_across_scenarios: BTreeSet<String> = BTreeSet::new();
    let mut seen_merge_shas_across_scenarios: Vec<String> = Vec::new();
    let mut total_resolved_inbox: u64 = 0;
    let mut total_passed: u64 = 0;
    let mut total_tests: u64 = 0;
    let mut scenarios: Vec<ScenarioScore> = Vec::with_capacity(json_paths.len());

    for path in &json_paths {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("fixture.json")
            .to_string();
        let raw = fs::read_to_string(path)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        let fixture: EvalFixture = serde_json::from_str(&raw)
            .map_err(|err| format!("malformed fixture {}: {err}", path.display()))?;
        validate_fixture(&fixture, &file_name)?;

        let mut scenario_items: BTreeSet<String> = BTreeSet::new();
        for ev in &fixture.events {
            scenario_items.insert(ev.item_id.clone());
        }
        for m in &fixture.merged {
            scenario_items.insert(m.item_id.clone());
        }
        for c in &fixture.costs {
            scenario_items.insert(c.item_id.clone());
        }
        for item_id in scenario_items {
            if !seen_items_across_scenarios.insert(item_id.clone()) {
                return Err(format!(
                    "{file_name}: duplicate item_id '{item_id}' across scenarios"
                ));
            }
        }
        let mut scenario_merge_shas: Vec<String> = Vec::new();
        for m in &fixture.merged {
            let norm = m.merge_sha.trim().to_ascii_lowercase();
            if seen_merge_shas_across_scenarios
                .iter()
                .any(|existing| existing == &norm || shas_match(existing, &norm))
            {
                return Err(format!(
                    "{file_name}: duplicate or overlapping merge_sha '{}' across scenarios",
                    m.merge_sha
                ));
            }
            scenario_merge_shas.push(norm);
        }
        seen_merge_shas_across_scenarios.extend(scenario_merge_shas);

        let scenario_metrics = compute_metrics_with_extras(
            &fixture.events,
            &fixture.merged,
            &fixture.reverts,
            &fixture.costs,
            MetricsExtras {
                resolved_inbox_items: fixture.resolved_inbox_items,
                revise_rounds: None,
            },
        );
        let pass_rate = (fixture.hidden_tests.passed as f64) / (fixture.hidden_tests.total as f64);
        total_passed = total_passed.saturating_add(fixture.hidden_tests.passed);
        total_tests = total_tests.saturating_add(fixture.hidden_tests.total);
        total_resolved_inbox = total_resolved_inbox.saturating_add(fixture.resolved_inbox_items);

        all_events.extend(fixture.events);
        all_merged.extend(fixture.merged);
        all_reverts.extend(fixture.reverts);
        all_costs.extend(fixture.costs);

        scenarios.push(ScenarioScore {
            name: fixture.name,
            file: file_name,
            hidden_tests_passed: fixture.hidden_tests.passed,
            hidden_tests_total: fixture.hidden_tests.total,
            hidden_test_pass_rate: pass_rate,
            metrics: scenario_metrics,
        });
    }

    let metrics = compute_metrics_with_extras(
        &all_events,
        &all_merged,
        &all_reverts,
        &all_costs,
        MetricsExtras {
            resolved_inbox_items: total_resolved_inbox,
            revise_rounds: None,
        },
    );
    let pass_rate = (total_passed as f64) / (total_tests as f64);

    Ok(EvalScoreReport {
        fixture_dir: dir.display().to_string(),
        scenarios_count: scenarios.len(),
        hidden_tests: HiddenTestsReport {
            passed: total_passed,
            total: total_tests,
            pass_rate,
        },
        metrics,
        scenarios,
    })
}

pub fn validate_live_run_args(
    args: &[String],
    ci_env: Option<&str>,
) -> Result<LiveRunArgs, String> {
    validate_live_run_args_with_gha(args, ci_env, None)
}

pub fn validate_live_run_args_with_gha(
    args: &[String],
    ci_env: Option<&str>,
    github_actions_env: Option<&str>,
) -> Result<LiveRunArgs, String> {
    if is_ci_or_gha_env(ci_env, github_actions_env) {
        return Err(
            "refused: CI=true forbids live model evaluation (0 external calls made)".to_string(),
        );
    }

    let mut live = false;
    let mut max_cases: Option<u32> = None;
    let mut max_usd: Option<f64> = None;
    let mut fixtures_dir: Option<PathBuf> = None;
    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--live" => {
                live = true;
                idx += 1;
            }
            "--max-cases" => {
                let Some(val) = args.get(idx + 1) else {
                    return Err("missing value for --max-cases".to_string());
                };
                let parsed = val
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --max-cases '{val}'"))?;
                max_cases = Some(parsed);
                idx += 2;
            }
            "--max-usd" => {
                let Some(val) = args.get(idx + 1) else {
                    return Err("missing value for --max-usd".to_string());
                };
                let parsed = val
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --max-usd '{val}'"))?;
                max_usd = Some(parsed);
                idx += 2;
            }
            "--dir" | "--fixtures" => {
                let Some(val) = args.get(idx + 1) else {
                    return Err(format!("missing value for {}", args[idx]));
                };
                fixtures_dir = Some(PathBuf::from(val));
                idx += 2;
            }
            other => {
                return Err(format!("unknown option for run: {other}"));
            }
        }
    }

    if !live {
        return Err("refused: `af-factory-eval run` requires explicit --live".to_string());
    }
    let cases = max_cases.ok_or_else(|| {
        format!("refused: --max-cases <1..={LIVE_EVAL_MAX_CASES_CAP}> is required")
    })?;
    if cases == 0 || cases > LIVE_EVAL_MAX_CASES_CAP {
        return Err(format!(
            "refused: --max-cases {cases} out of allowed bounds 1..={LIVE_EVAL_MAX_CASES_CAP}"
        ));
    }
    let usd = max_usd
        .ok_or_else(|| format!("refused: --max-usd <0..={LIVE_EVAL_MAX_USD_CAP}> is required"))?;
    if !usd.is_finite() || usd <= 0.0 || usd > LIVE_EVAL_MAX_USD_CAP {
        return Err(format!(
            "refused: --max-usd {usd} out of allowed finite bounds (0, {LIVE_EVAL_MAX_USD_CAP}]"
        ));
    }

    Ok(LiveRunArgs {
        live,
        max_cases: cases,
        max_usd: usd,
        fixtures_dir,
    })
}

fn usage_text() -> &'static str {
    "Usage:\n  af-factory-eval score <fixtures-dir>\n  af-factory-eval run --live --max-cases <N> --max-usd <AMT> [--fixtures <dir>]\n"
}

pub fn run_cli_with_env(args: &[String], ci_env: Option<&str>) -> CliOutcome {
    run_cli_with_envs(args, ci_env, None)
}

pub fn run_cli_with_envs(
    args: &[String],
    ci_env: Option<&str>,
    github_actions_env: Option<&str>,
) -> CliOutcome {
    let Some(cmd) = args.first().map(String::as_str) else {
        return CliOutcome {
            exit_code: 2,
            stdout: String::new(),
            stderr: usage_text().to_string(),
        };
    };
    match cmd {
        "-h" | "--help" | "help" => CliOutcome {
            exit_code: 0,
            stdout: usage_text().to_string(),
            stderr: String::new(),
        },
        "score" => {
            if args.len() != 2 {
                return CliOutcome {
                    exit_code: 2,
                    stdout: String::new(),
                    stderr: "Usage: af-factory-eval score <fixtures-dir>\n".to_string(),
                };
            }
            match score_fixture_dir(Path::new(&args[1])) {
                Ok(report) => match serde_json::to_string_pretty(&report) {
                    Ok(json) => CliOutcome {
                        exit_code: 0,
                        stdout: format!("{json}\n"),
                        stderr: String::new(),
                    },
                    Err(err) => CliOutcome {
                        exit_code: 1,
                        stdout: String::new(),
                        stderr: format!("failed to serialize eval report: {err}\n"),
                    },
                },
                Err(err) => CliOutcome {
                    exit_code: 1,
                    stdout: String::new(),
                    stderr: format!("af-factory-eval score failed: {err}\n"),
                },
            }
        }
        "run" => match validate_live_run_args_with_gha(&args[1..], ci_env, github_actions_env) {
            Ok(cfg) => CliOutcome {
                exit_code: 2,
                stdout: String::new(),
                stderr: format!(
                    "refused: live_eval_manual_only (validated caps max_cases={}, max_usd={:.2}; 0 paid/live model calls made)\n",
                    cfg.max_cases, cfg.max_usd
                ),
            },
            Err(err) => CliOutcome {
                exit_code: 2,
                stdout: String::new(),
                stderr: format!("{err}\n"),
            },
        },
        other => CliOutcome {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("unknown subcommand '{other}'\n{}", usage_text()),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-factory-eval-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn s_args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn score_fails_closed_on_missing_empty_and_malformed_fixtures() {
        let root = unique_temp_dir("fail-closed");
        let missing = root.join("missing");
        let out_missing =
            run_cli_with_env(&s_args(&["score", missing.to_str().expect("utf8")]), None);
        assert_ne!(out_missing.exit_code, 0);

        let empty_dir = root.join("empty");
        fs::create_dir_all(&empty_dir).expect("mkdir empty");
        let out_empty =
            run_cli_with_env(&s_args(&["score", empty_dir.to_str().expect("utf8")]), None);
        assert_ne!(out_empty.exit_code, 0);

        let bad_dir = root.join("bad");
        fs::create_dir_all(&bad_dir).expect("mkdir bad");
        fs::write(bad_dir.join("broken.json"), "{not-valid-json").expect("write bad json");
        let out_bad = run_cli_with_env(&s_args(&["score", bad_dir.to_str().expect("utf8")]), None);
        assert_ne!(out_bad.exit_code, 0);

        let invalid_bounds_dir = root.join("invalid-bounds");
        fs::create_dir_all(&invalid_bounds_dir).expect("mkdir invalid-bounds");
        fs::write(
            invalid_bounds_dir.join("bad_tests.json"),
            r#"{"name":"bad","events":[],"merged":[],"reverts":[],"costs":[],"hidden_tests":{"passed":5,"total":3}}"#,
        )
        .expect("write bad tests");
        let out_bounds = run_cli_with_env(
            &s_args(&["score", invalid_bounds_dir.to_str().expect("utf8")]),
            None,
        );
        assert_ne!(out_bounds.exit_code, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_live_refuses_ci_and_enforces_explicit_caps_without_live_calls() {
        let ci_refused = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "1.5"]),
            Some("true"),
        );
        assert_eq!(ci_refused.exit_code, 2);
        assert!(ci_refused.stderr.contains("CI=true"));

        let ci_one_refused = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "1.5"]),
            Some("1"),
        );
        assert_eq!(ci_one_refused.exit_code, 2);

        let no_live = run_cli_with_env(
            &s_args(&["run", "--max-cases", "2", "--max-usd", "1.5"]),
            None,
        );
        assert_eq!(no_live.exit_code, 2);

        let zero_cases = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "0", "--max-usd", "1.5"]),
            None,
        );
        assert_eq!(zero_cases.exit_code, 2);

        let over_cases = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "99", "--max-usd", "1.5"]),
            None,
        );
        assert_eq!(over_cases.exit_code, 2);

        let missing_usd = run_cli_with_env(&s_args(&["run", "--live", "--max-cases", "2"]), None);
        assert_eq!(missing_usd.exit_code, 2);

        let neg_usd = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "-1"]),
            None,
        );
        assert_eq!(neg_usd.exit_code, 2);

        let nan_usd = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "NaN"]),
            None,
        );
        assert_eq!(nan_usd.exit_code, 2);

        let over_usd = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "50.0"]),
            None,
        );
        assert_eq!(over_usd.exit_code, 2);

        let valid_stub = run_cli_with_env(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "5.0"]),
            None,
        );
        assert_eq!(valid_stub.exit_code, 2);
        assert!(valid_stub.stderr.contains("live_eval_manual_only"));
        assert!(valid_stub.stderr.contains("0 paid/live model calls made"));
    }

    #[test]
    fn score_repo_fixtures_produces_deterministic_summary() {
        let fixtures_dir =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tools/factory-eval/fixtures");
        let out = run_cli_with_env(
            &s_args(&["score", fixtures_dir.to_str().expect("utf8")]),
            Some("true"),
        );
        assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
        let parsed: EvalScoreReport = serde_json::from_str(&out.stdout).expect("parse score json");
        assert_eq!(parsed.scenarios_count, 4);
        assert_eq!(parsed.hidden_tests.passed, 10);
        assert_eq!(parsed.hidden_tests.total, 13);
        assert_eq!(parsed.metrics.merged_count, 4);
        assert_eq!(parsed.metrics.reverted_within_14d_count, 1);
        assert_eq!(parsed.metrics.revert_rate_14d, Some(0.25));
        assert_eq!(parsed.metrics.first_try_ready_count, 3);
        assert_eq!(parsed.metrics.first_try_pass_rate, Some(0.75));
        assert_eq!(parsed.metrics.resolved_inbox_items, 1);
        assert_eq!(parsed.metrics.human_interventions, 4);
        assert_eq!(parsed.metrics.revise_rounds, None);
    }

    #[test]
    fn score_rejects_duplicate_merge_sha_across_scenarios_and_run_refuses_ci_parity() {
        let root = unique_temp_dir("dup-sha-and-ci");
        let dup_dir = root.join("dup-sha");
        fs::create_dir_all(&dup_dir).expect("mkdir dup");
        fs::write(
            dup_dir.join("01.json"),
            r#"{"name":"s1","events":[],"merged":[{"item_id":"i1","merge_sha":"aaaa1111bbbb2222cccc3333dddd4444eeee5555","merged_at":1000}],"reverts":[],"costs":[],"hidden_tests":{"passed":1,"total":1}}"#,
        )
        .expect("write 01");
        fs::write(
            dup_dir.join("02.json"),
            r#"{"name":"s2","events":[],"merged":[{"item_id":"i2","merge_sha":"aaaa1111bbbb2222","merged_at":1000}],"reverts":[],"costs":[],"hidden_tests":{"passed":1,"total":1}}"#,
        )
        .expect("write 02");
        let dup_out = run_cli_with_env(&s_args(&["score", dup_dir.to_str().expect("utf8")]), None);
        assert_ne!(dup_out.exit_code, 0);
        assert!(dup_out.stderr.contains("merge_sha"));

        for ci_val in ["yes", "ON", "True"] {
            let out = run_cli_with_env(
                &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "1.5"]),
                Some(ci_val),
            );
            assert_eq!(out.exit_code, 2, "ci_val={ci_val}");
        }
        let gha_out = run_cli_with_envs(
            &s_args(&["run", "--live", "--max-cases", "2", "--max-usd", "1.5"]),
            None,
            Some("true"),
        );
        assert_eq!(gha_out.exit_code, 2);

        let _ = fs::remove_dir_all(&root);
    }
}
