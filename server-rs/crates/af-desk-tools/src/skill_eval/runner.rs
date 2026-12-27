use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use af_review_gate::submission::normalize_model_family;
use serde_json::{Map, Value, json};

use crate::eval_golden::round_decimals;

use super::constants::{
    BUCKET_INFRA_NOISE, BUCKET_MODEL_QUALITY, DEFAULT_MIN_HOLDOUT_CASES, DEFAULT_STALL_THRESHOLD,
    EXIT_ARCH_OR_CI_GAP, EXIT_BENCHMARK_TAMPERED, EXIT_BUDGET_EXCEEDED, EXIT_ESCALATE_STEP_BACK,
    EXIT_OK, EXIT_REVERTED_OVERFIT, EXIT_USAGE_ERROR, LEDGER_SCHEMA_VERSION, MAX_HILL_ROUNDS,
    SCHEMA_VERSION, VERDICT_BENCHMARK_TAMPERED, VERDICT_BLOCKED_ARCH_GAP, VERDICT_BUDGET_EXCEEDED,
    VERDICT_ESCALATE_STEP_BACK, VERDICT_PASS, VERDICT_REVERTED_OVERFIT,
};
use super::evaluator::evaluate_skill_bundle;
use super::gates::{
    EvalCostMetrics, ExtractedCostMetrics, GradeOutcome, OverfitVerdict, RegradeConsistencyVerdict,
    StallSignals, classify_effective_eval_outcomes, classify_stall_root_causes,
    compute_benchmark_case_pass_rate, evaluate_cost_parity_with_cases, evaluate_noise_floor,
    evaluate_overfit, evaluate_saturation, extract_cost_metrics_with_cases_mode,
    extract_grade_outcomes_from_report, extract_stale_model_prior_flag, extract_trial_scores_mode,
    invalid_cost_parity_public_verdict, invalid_noise_floor_public_verdict,
    load_regrade_outcomes_from_dir, regrade_not_provided_verdict, run_regrade_check_outcomes,
    validate_cost_ratio, validate_min_delta, validate_noise_floor_multiplier,
};
use super::sealed::{
    BenchmarkSeal, BenchmarkTamperedError, HoldoutDirSeal, HoldoutValidationError,
    capture_benchmark_seal, capture_external_holdout_dir, holdout_verdict_from_dir_seal,
    holdout_verdict_from_error, verify_benchmark_seal, verify_external_holdout_dir_seal,
};
use super::skill_bundle::{load_skill_bundle, resolve_skill_md_path};
use super::taxonomy::{EvalFailure, build_promote_to_rule_ticket};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigValidationError(pub String);

impl fmt::Display for ConfigValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone)]
pub struct CandidateProposal {
    pub round_number: usize,
    pub skill_path: PathBuf,
    pub description: String,
    pub estimated_cost_usd: f64,
    pub traces: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct HillClimbConfig {
    pub max_rounds: isize,
    pub rounds_used: isize,
    pub ledger_path: Option<PathBuf>,
    pub layer: i32,
    pub live_llm: bool,
    pub budget_usd: f64,
    pub executor_model: String,
    pub judge_model: String,
    pub enforce_cost_parity: bool,
    pub max_cost_ratio: Option<f64>,
    pub min_delta: Option<f64>,
    pub noise_floor_multiplier: Option<f64>,
    pub external_holdout_dir: Option<PathBuf>,
    pub holdout_manifest: Option<PathBuf>,
    pub require_sealed_holdout: bool,
    pub min_holdout_cases: Option<usize>,
    pub repo_root: Option<PathBuf>,
    pub regrade_traces_dir: Option<PathBuf>,
}

impl Default for HillClimbConfig {
    fn default() -> Self {
        Self {
            max_rounds: MAX_HILL_ROUNDS as isize,
            rounds_used: 0,
            ledger_path: None,
            layer: 0,
            live_llm: false,
            budget_usd: 0.0,
            executor_model: String::new(),
            judge_model: String::new(),
            enforce_cost_parity: false,
            max_cost_ratio: None,
            min_delta: None,
            noise_floor_multiplier: None,
            external_holdout_dir: None,
            holdout_manifest: None,
            require_sealed_holdout: false,
            min_holdout_cases: None,
            repo_root: None,
            regrade_traces_dir: None,
        }
    }
}

fn is_ci_environment() -> bool {
    let raw = env::var("CI").unwrap_or_default();
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

impl HillClimbConfig {
    pub fn validate(&self) -> Result<(), ConfigValidationError> {
        if self.max_rounds < 1 || self.max_rounds > MAX_HILL_ROUNDS as isize {
            return Err(ConfigValidationError(format!(
                "max_rounds must be between 1 and MAX_HILL_ROUNDS ({MAX_HILL_ROUNDS}); got {}",
                self.max_rounds
            )));
        }
        if self.rounds_used < 0 {
            return Err(ConfigValidationError(format!(
                "rounds_used must be >= 0; got {}",
                self.rounds_used
            )));
        }
        if self.layer != 0 && self.layer != 1 {
            return Err(ConfigValidationError(format!(
                "Unsupported layer: {} (expected 0 or 1)",
                self.layer
            )));
        }
        if self.live_llm && is_ci_environment() {
            return Err(ConfigValidationError(
                "paid_llm_forbidden_in_ci: --live-llm cannot run when CI is set".to_string(),
            ));
        }
        if self.layer == 0 && self.live_llm {
            return Err(ConfigValidationError(
                "Layer 0 is strictly offline; --live-llm requires --layer 1".to_string(),
            ));
        }
        if !self.budget_usd.is_finite() || self.budget_usd < 0.0 {
            return Err(ConfigValidationError(format!(
                "budget_usd must be >= 0; got {}",
                self.budget_usd
            )));
        }
        if self.layer == 1 {
            if self.budget_usd <= 0.0 {
                return Err(ConfigValidationError(
                    "Layer 1 requires a positive --budget-usd cap".to_string(),
                ));
            }
            let executor_family = normalize_model_family(&self.executor_model);
            let judge_family = normalize_model_family(&self.judge_model);
            if executor_family.is_empty() || judge_family.is_empty() {
                return Err(ConfigValidationError(
                    "Layer 1 requires non-empty --executor-model and --judge-model".to_string(),
                ));
            }
            if executor_family == judge_family {
                return Err(ConfigValidationError(format!(
                    "Cross-model judge required: judge_model family ('{judge_family}') must differ from executor_model family ('{executor_family}')"
                )));
            }
        }
        if let Some(ratio) = self.max_cost_ratio {
            validate_cost_ratio(ratio).map_err(ConfigValidationError)?;
        }
        if let Some(delta) = self.min_delta {
            validate_min_delta(delta).map_err(ConfigValidationError)?;
        }
        if let Some(mult) = self.noise_floor_multiplier {
            validate_noise_floor_multiplier(mult).map_err(ConfigValidationError)?;
        }
        if let Some(min_cases) = self.min_holdout_cases
            && min_cases == 0
        {
            return Err(ConfigValidationError(
                "min_holdout_cases must be >= 1".to_string(),
            ));
        }
        if self.require_sealed_holdout && self.external_holdout_dir.is_none() {
            return Err(ConfigValidationError(
                "external_holdout_dir_required: --require-sealed-holdout requires --external-holdout-dir".to_string(),
            ));
        }
        if self.holdout_manifest.is_some() && self.external_holdout_dir.is_none() {
            return Err(ConfigValidationError(
                "holdout_manifest_requires_external_holdout_dir: --holdout-manifest requires --external-holdout-dir".to_string(),
            ));
        }
        if let Some(ref dir) = self.regrade_traces_dir
            && !dir.is_dir()
        {
            return Err(ConfigValidationError(format!(
                "regrade_traces_dir_not_found: {}",
                dir.display()
            )));
        }
        Ok(())
    }
}

fn ledger_key(skill_id: &str, benchmark_sha256: &str) -> String {
    format!("{skill_id}::{benchmark_sha256}")
}

fn read_ledger_doc(ledger_path: &Path) -> Result<Map<String, Value>, String> {
    if !ledger_path.exists() {
        return Ok(Map::new());
    }
    let raw = fs::read_to_string(ledger_path)
        .map_err(|err| format!("Failed to read ledger {}: {err}", ledger_path.display()))?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "Invalid rounds ledger JSON in {}: {err}",
            ledger_path.display()
        )
    })?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| format!("Invalid rounds ledger JSON in {}", ledger_path.display()))?;
    let entries = obj
        .get("entries")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Invalid rounds ledger entries in {}", ledger_path.display()))?;
    Ok(entries.clone())
}

fn read_ledger_rounds_used(
    ledger_path: Option<&Path>,
    skill_id: &str,
    benchmark_sha256: &str,
) -> Result<usize, String> {
    let Some(path) = ledger_path else {
        return Ok(0);
    };
    let entries = read_ledger_doc(path)?;
    let key = ledger_key(skill_id, benchmark_sha256);
    let Some(entry) = entries.get(&key).and_then(Value::as_object) else {
        return Ok(0);
    };
    let Some(raw_val) = entry.get("roundsUsed") else {
        return Ok(0);
    };
    let Some(raw_i64) = raw_val.as_i64() else {
        return Err(format!(
            "Corrupt roundsUsed value in ledger {}",
            path.display()
        ));
    };
    if raw_i64 < 0 {
        return Err(format!(
            "Corrupt roundsUsed value in ledger {}",
            path.display()
        ));
    }
    Ok(raw_i64 as usize)
}

fn write_ledger_rounds_used(
    ledger_path: Option<&Path>,
    skill_id: &str,
    benchmark_sha256: &str,
    cumulative_rounds: usize,
    verdict: &str,
) -> Result<(), String> {
    let Some(path) = ledger_path else {
        return Ok(());
    };
    let mut entries = read_ledger_doc(path)?;
    let key = ledger_key(skill_id, benchmark_sha256);
    let prior = entries
        .get(&key)
        .and_then(Value::as_object)
        .and_then(|e| e.get("roundsUsed"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    entries.insert(
        key,
        json!({
            "skillId": skill_id,
            "benchmarkSha256": benchmark_sha256,
            "roundsUsed": prior.max(cumulative_rounds),
            "lastVerdict": verdict,
        }),
    );
    let doc = json!({
        "schemaVersion": LEDGER_SCHEMA_VERSION,
        "entries": entries,
    });
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ledger.json".to_string());
    let tmp_path = path.with_file_name(format!(".{fname}.{}.tmp", std::process::id()));
    let rendered =
        serde_json::to_string_pretty(&doc).map_err(|err| format!("Ledger encode error: {err}"))?;
    fs::write(&tmp_path, format!("{rendered}\n"))
        .map_err(|err| format!("Failed to write {}: {err}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .map_err(|err| format!("Failed to replace {}: {err}", path.display()))?;
    Ok(())
}

pub fn is_strict_monotonic_improvement(
    incumbent_eval: &Value,
    candidate_eval: &Value,
) -> (bool, String) {
    let incumbent_passed_critical: BTreeSet<&str> = incumbent_eval
        .get("passedCriticalChecks")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let candidate_failed_critical: BTreeSet<&str> = candidate_eval
        .get("failedCriticalChecks")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let regressed: Vec<&str> = incumbent_passed_critical
        .intersection(&candidate_failed_critical)
        .copied()
        .collect();
    if !regressed.is_empty() {
        return (
            false,
            format!("critical_check_regressed:{}", regressed.join(",")),
        );
    }

    let inc_crit_fail = incumbent_eval
        .get("criticalFailureCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cand_crit_fail = candidate_eval
        .get("criticalFailureCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if cand_crit_fail > inc_crit_fail {
        return (
            false,
            format!("critical_failure_count_increased:{inc_crit_fail}->{cand_crit_fail}"),
        );
    }

    let inc_score = incumbent_eval
        .get("score")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let cand_score = candidate_eval
        .get("score")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if cand_score <= inc_score {
        return (
            false,
            format!("no_strict_score_improvement:{inc_score:.4}->{cand_score:.4}"),
        );
    }

    (
        true,
        format!("strict_improvement:{inc_score:.4}->{cand_score:.4}"),
    )
}

fn tampered_report(
    skill_path: &Path,
    benchmark_path: &Path,
    error: &BenchmarkTamperedError,
    rounds_history: &[Value],
    max_rounds: usize,
    prior_rounds_used: usize,
) -> Value {
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_BENCHMARK_TAMPERED,
        "exitCode": EXIT_BENCHMARK_TAMPERED,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": rounds_history.len(),
        "cumulativeRoundsUsed": prior_rounds_used + rounds_history.len(),
        "paidLlmCalls": 0,
        "skillPath": skill_path.display().to_string(),
        "benchmarkPath": benchmark_path.display().to_string(),
        "tamperDetail": {
            "path": error.path.display().to_string(),
            "reason": error.reason,
            "expectedSha256": error.expected,
            "actualSha256": error.actual,
        },
        "rounds": rounds_history,
    })
}

fn arch_gap_report(
    incumbent_eval: &Value,
    benchmark_path: &Path,
    seal: &BenchmarkSeal,
    rounds_history: &[Value],
    max_rounds: usize,
    blocking_failures: &[EvalFailure],
    prior_rounds_used: usize,
) -> Value {
    let skill_id = incumbent_eval
        .get("skillId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let skill_version = incumbent_eval
        .get("skillVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let ticket = build_promote_to_rule_ticket(skill_id, skill_version, blocking_failures);
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_BLOCKED_ARCH_GAP,
        "exitCode": EXIT_ARCH_OR_CI_GAP,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": rounds_history.len(),
        "cumulativeRoundsUsed": prior_rounds_used + rounds_history.len(),
        "paidLlmCalls": 0,
        "patchAllowed": false,
        "benchmarkPath": benchmark_path.display().to_string(),
        "benchmarkSha256": seal.digest_sha256,
        "incumbent": incumbent_eval,
        "promoteToRuleTicket": ticket,
        "rounds": rounds_history,
    })
}

pub fn make_candidate_list_proposer(
    candidate_paths: Vec<PathBuf>,
) -> impl FnMut(usize, &Value) -> Option<CandidateProposal> {
    move |round_number: usize, _incumbent_eval: &Value| {
        let index = round_number.checked_sub(1)?;
        let path = candidate_paths.get(index)?;
        Some(CandidateProposal {
            round_number,
            skill_path: path.clone(),
            description: format!("candidate_revision_round_{round_number}"),
            estimated_cost_usd: 0.0,
            traces: None,
        })
    }
}

pub fn make_candidate_list_proposer_with_traces(
    candidate_paths: Vec<PathBuf>,
    candidate_traces: Vec<Option<Value>>,
) -> impl FnMut(usize, &Value) -> Option<CandidateProposal> {
    move |round_number: usize, _incumbent_eval: &Value| {
        let index = round_number.checked_sub(1)?;
        let path = candidate_paths.get(index)?;
        let traces = candidate_traces.get(index).cloned().flatten();
        Some(CandidateProposal {
            round_number,
            skill_path: path.clone(),
            description: format!("candidate_revision_round_{round_number}"),
            estimated_cost_usd: 0.0,
            traces,
        })
    }
}

fn holdout_failure_report(
    skill_path: &Path,
    benchmark_path: &Path,
    holdout_path: &Path,
    err: &HoldoutValidationError,
    min_cases: usize,
    max_rounds: usize,
    prior_rounds_used: usize,
) -> Value {
    let (verdict, exit_code) = match err {
        HoldoutValidationError::Tampered(_) => {
            (VERDICT_BENCHMARK_TAMPERED, EXIT_BENCHMARK_TAMPERED)
        }
        _ => (VERDICT_ESCALATE_STEP_BACK, EXIT_USAGE_ERROR),
    };
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "verdict": verdict,
        "exitCode": exit_code,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": 0,
        "cumulativeRoundsUsed": prior_rounds_used,
        "paidLlmCalls": 0,
        "patchAllowed": false,
        "skillPath": skill_path.display().to_string(),
        "benchmarkPath": benchmark_path.display().to_string(),
        "reason": err.reason(),
        "detail": err.to_string(),
        "holdoutVerdict": holdout_verdict_from_error(holdout_path, err, min_cases),
        "rounds": [],
    })
}

fn attach_holdout_verdict(report: &mut Value, verdict: Option<Value>) {
    if let (Some(obj), Some(v)) = (report.as_object_mut(), verdict) {
        obj.insert("holdoutVerdict".to_string(), v);
    }
}

fn attach_saturation(report: &mut Value, eval_report: &Value) -> bool {
    let maybe_rate = compute_benchmark_case_pass_rate(eval_report);
    let (sat_json, saturated, warning) = match maybe_rate {
        Some(pass_rate) => {
            let sat = evaluate_saturation(pass_rate, None);
            (sat.to_json(), sat.saturated, sat.warning)
        }
        None => (
            json!({
                "valid": false,
                "saturated": false,
                "passRate": Value::Null,
                "threshold": super::constants::SATURATION_PASS_RATE_THRESHOLD,
                "warning": Value::Null,
                "recommendation": Value::Null,
            }),
            false,
            None,
        ),
    };
    if let Some(obj) = report.as_object_mut() {
        obj.insert("saturation".to_string(), sat_json);
        if let Some(warn) = warning {
            let entry = obj
                .entry("warnings".to_string())
                .or_insert_with(|| json!([]));
            if let Some(arr) = entry.as_array_mut()
                && !arr.iter().any(|v| v.as_str() == Some(warn))
            {
                arr.push(json!(warn));
            }
        }
    }
    saturated
}

fn restore_original_skill(
    initial_path: &Path,
    original_bytes: &[u8],
    expected_bundle_sha256: &str,
) -> Result<bool, String> {
    let current = fs::read(initial_path).ok();
    let needs_restore = current.as_deref() != Some(original_bytes);
    if needs_restore {
        if let Some(parent) = initial_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
        }
        let fname = initial_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "SKILL.md".to_string());
        let tmp_path =
            initial_path.with_file_name(format!(".{fname}.{}.restore.tmp", std::process::id()));
        fs::write(&tmp_path, original_bytes)
            .map_err(|err| format!("Failed to write {}: {err}", tmp_path.display()))?;
        fs::rename(&tmp_path, initial_path)
            .map_err(|err| format!("Failed to restore {}: {err}", initial_path.display()))?;
    }
    let restored_bundle = load_skill_bundle(initial_path)?;
    if !expected_bundle_sha256.is_empty() && restored_bundle.bundle_sha256 != expected_bundle_sha256
    {
        return Err(format!(
            "Restored skill bundleSha256 mismatch: expected {expected_bundle_sha256}, got {}",
            restored_bundle.bundle_sha256
        ));
    }
    Ok(needs_restore)
}

fn mark_reverted_rounds(rounds_history: &mut [Value]) {
    for entry in rounds_history.iter_mut() {
        if let Some(obj) = entry.as_object_mut()
            && obj.get("decision").and_then(Value::as_str) == Some("keep")
        {
            obj.insert("decision".to_string(), json!("reverted"));
            obj.insert("accepted".to_string(), json!(false));
            obj.insert("revertReason".to_string(), json!(VERDICT_REVERTED_OVERFIT));
        }
    }
}

fn run_regrade_gate<G>(
    report: &Value,
    regrader: &mut Option<G>,
    regrade_traces_dir: Option<&Path>,
    regrade_file_name: &str,
    skill_path: &Path,
    benchmark_doc: &Value,
) -> Result<RegradeConsistencyVerdict, String>
where
    G: FnMut(usize, &Value) -> Vec<GradeOutcome>,
{
    if let Some(grader) = regrader.as_mut() {
        return Ok(run_regrade_check_outcomes(|pass| grader(pass, report)));
    }
    if let Some(dir) = regrade_traces_dir {
        let second_pass =
            load_regrade_outcomes_from_dir(dir, regrade_file_name, skill_path, benchmark_doc)?;
        return Ok(run_regrade_check_outcomes(|pass| {
            if pass == 0 {
                extract_grade_outcomes_from_report(report)
            } else {
                second_pass.clone()
            }
        }));
    }
    Ok(regrade_not_provided_verdict())
}

fn check_holdout_overfit(
    incumbent_path: &Path,
    hseal: &HoldoutDirSeal,
    min_holdout_cases: usize,
    baseline_score: f64,
    candidate_train_score: f64,
    baseline_holdout_score: Option<f64>,
) -> Result<(Value, bool, OverfitVerdict), BenchmarkTamperedError> {
    let (hv, ok, cand_h) = verify_and_evaluate_holdout(incumbent_path, hseal, min_holdout_cases)?;
    let ov = evaluate_overfit(
        baseline_score,
        candidate_train_score,
        baseline_holdout_score.unwrap_or(f64::NAN),
        cand_h.unwrap_or(f64::NAN),
    );
    Ok((hv, ok, ov))
}

fn verify_and_evaluate_holdout(
    incumbent_path: &Path,
    holdout_seal: &HoldoutDirSeal,
    min_cases: usize,
) -> Result<(Value, bool, Option<f64>), BenchmarkTamperedError> {
    verify_external_holdout_dir_seal(holdout_seal)?;
    let outcome = evaluate_skill_bundle(incumbent_path, Some(&holdout_seal.benchmark_doc), None)
        .map_err(|err| {
            BenchmarkTamperedError::new(
                &holdout_seal.holdout_dir,
                "valid_holdout_eval",
                err,
                "holdout_eval_error",
            )
        })?;
    let passed = outcome
        .report
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let score = outcome.report.get("score").and_then(Value::as_f64);
    let verdict = holdout_verdict_from_dir_seal(holdout_seal, min_cases, Some(passed), score);
    Ok((verdict, passed, score))
}

struct RevertedOverfitReport<'a> {
    seal: &'a BenchmarkSeal,
    initial_incumbent_path: &'a Path,
    initial_incumbent_report: &'a Value,
    original_bundle_sha256: &'a str,
    overwritten_and_restored: bool,
    baseline_score: f64,
    candidate_train_score: f64,
    overfit_json: Value,
    holdout_verdict: Value,
    rounds_history: &'a mut [Value],
    max_rounds: usize,
    prior_rounds_used: usize,
    spent_usd: f64,
}

fn reverted_overfit_report(ctx: RevertedOverfitReport<'_>) -> Value {
    mark_reverted_rounds(ctx.rounds_history);
    let cumulative_now = ctx.prior_rounds_used + ctx.rounds_history.len();
    let mut report = json!({
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_REVERTED_OVERFIT,
        "exitCode": EXIT_REVERTED_OVERFIT,
        "maxRounds": ctx.max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": ctx.prior_rounds_used,
        "roundsExecuted": ctx.rounds_history.len(),
        "cumulativeRoundsUsed": cumulative_now,
        "paidLlmCalls": 0,
        "patchAllowed": false,
        "nextAction": "revert_overfit_candidate_do_not_promote",
        "spentUsd": round_decimals(ctx.spent_usd, 6),
        "benchmarkPath": ctx.seal.benchmark_path.display().to_string(),
        "benchmarkSha256": ctx.seal.digest_sha256,
        "baselineScore": ctx.baseline_score,
        "finalScore": ctx.baseline_score,
        "revertedCandidateScore": ctx.candidate_train_score,
        "revertedToSkillPath": ctx.initial_incumbent_path.display().to_string(),
        "restoredOriginalSkill": true,
        "skillFileOverwrittenAndRestored": ctx.overwritten_and_restored,
        "originalBundleSha256": ctx.original_bundle_sha256,
        "incumbentSkillPath": ctx.initial_incumbent_path.display().to_string(),
        "incumbent": ctx.initial_incumbent_report,
        "overfitVerdict": ctx.overfit_json,
        "rounds": ctx.rounds_history,
    });
    attach_holdout_verdict(&mut report, Some(ctx.holdout_verdict));
    attach_saturation(&mut report, ctx.initial_incumbent_report);
    report
}

fn finalize_non_pass_with_holdout(
    mut report: Value,
    incumbent_path: &Path,
    holdout_seal: Option<&HoldoutDirSeal>,
    min_cases: usize,
    rounds_history: &[Value],
    max_rounds: usize,
    prior_rounds_used: usize,
) -> Value {
    let Some(hseal) = holdout_seal else {
        return report;
    };
    if let Err(err) = verify_external_holdout_dir_seal(hseal) {
        let mut tampered = tampered_report(
            incumbent_path,
            &hseal.holdout_dir,
            &err,
            rounds_history,
            max_rounds,
            prior_rounds_used,
        );
        attach_holdout_verdict(
            &mut tampered,
            Some(holdout_verdict_from_error(
                &hseal.holdout_dir,
                &HoldoutValidationError::Tampered(err),
                min_cases,
            )),
        );
        return tampered;
    }
    attach_holdout_verdict(
        &mut report,
        Some(holdout_verdict_from_dir_seal(hseal, min_cases, None, None)),
    );
    report
}

pub fn run_hill_climb<F>(
    skill_path: &Path,
    benchmark_path: &Path,
    config: &HillClimbConfig,
    proposer: Option<F>,
    manifest_path: Option<&Path>,
    baseline_traces: Option<&Value>,
) -> Result<Value, String>
where
    F: FnMut(usize, &Value) -> Option<CandidateProposal>,
{
    run_hill_climb_with_regrader::<F, fn(usize, &Value) -> Vec<GradeOutcome>>(
        skill_path,
        benchmark_path,
        config,
        proposer,
        None,
        manifest_path,
        baseline_traces,
    )
}

pub fn run_hill_climb_with_regrader<F, G>(
    skill_path: &Path,
    benchmark_path: &Path,
    config: &HillClimbConfig,
    mut proposer: Option<F>,
    mut regrader: Option<G>,
    manifest_path: Option<&Path>,
    baseline_traces: Option<&Value>,
) -> Result<Value, String>
where
    F: FnMut(usize, &Value) -> Option<CandidateProposal>,
    G: FnMut(usize, &Value) -> Vec<GradeOutcome>,
{
    config.validate().map_err(|e| e.to_string())?;
    let max_rounds = config.max_rounds as usize;
    let config_rounds_used = config.rounds_used as usize;
    let min_holdout_cases = config
        .min_holdout_cases
        .unwrap_or(DEFAULT_MIN_HOLDOUT_CASES);
    let cost_parity_required = config.enforce_cost_parity || config.max_cost_ratio.is_some();
    let noise_floor_requested =
        config.min_delta.is_some() || config.noise_floor_multiplier.is_some();

    let mut rounds_history: Vec<Value> = Vec::new();
    let holdout_seal = if let Some(ref holdout_dir) = config.external_holdout_dir {
        let require_manifest = true;
        match capture_external_holdout_dir(
            holdout_dir,
            config.holdout_manifest.as_deref(),
            config.repo_root.as_deref(),
            require_manifest,
            min_holdout_cases,
        ) {
            Ok(s) => Some(s),
            Err(err) => {
                return Ok(holdout_failure_report(
                    skill_path,
                    benchmark_path,
                    holdout_dir,
                    &err,
                    min_holdout_cases,
                    max_rounds,
                    config_rounds_used,
                ));
            }
        }
    } else {
        None
    };

    let seal = match capture_benchmark_seal(benchmark_path, manifest_path, true) {
        Ok(s) => s,
        Err(err) => {
            let report = tampered_report(
                skill_path,
                benchmark_path,
                &err,
                &rounds_history,
                max_rounds,
                config_rounds_used,
            );
            return Ok(finalize_non_pass_with_holdout(
                report,
                skill_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                config_rounds_used,
            ));
        }
    };

    let resolved_skill_path = resolve_skill_md_path(skill_path)?;
    let mut incumbent_outcome = evaluate_skill_bundle(
        &resolved_skill_path,
        Some(&seal.benchmark_doc),
        baseline_traces,
    )?;
    let baseline_cost = if cost_parity_required {
        extract_cost_metrics_with_cases_mode(baseline_traces, true)?
    } else {
        extract_cost_metrics_with_cases_mode(baseline_traces, false)?
    };
    let mut incumbent_trial_scores =
        extract_trial_scores_mode(baseline_traces, noise_floor_requested)?;
    let mut incumbent_path = skill_path.to_path_buf();
    let initial_incumbent_path = skill_path.to_path_buf();
    let initial_skill_md_path = resolved_skill_path;
    let original_skill_bytes = fs::read(&initial_skill_md_path).map_err(|err| {
        format!(
            "Failed to read original skill {}: {err}",
            initial_skill_md_path.display()
        )
    })?;
    let original_bundle_sha256 = incumbent_outcome
        .report
        .get("bundleSha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut last_accepted_skill_path = initial_skill_md_path.clone();
    let mut last_accepted_skill_bytes = original_skill_bytes.clone();
    let mut last_accepted_bundle_sha256 = original_bundle_sha256.clone();
    let initial_incumbent_report = incumbent_outcome.report.clone();
    let baseline_infra_noise =
        classify_effective_eval_outcomes(Some(&seal.benchmark_doc), baseline_traces);
    let baseline_has_infra_noise = baseline_infra_noise.infra_noise_count > 0;
    let mut baseline_holdout_score: Option<f64> = None;
    if let Some(ref hseal) = holdout_seal {
        match verify_and_evaluate_holdout(&initial_incumbent_path, hseal, min_holdout_cases) {
            Ok((_hv, _ok, base_h)) => baseline_holdout_score = base_h,
            Err(err) => {
                let mut report = tampered_report(
                    &initial_incumbent_path,
                    &hseal.holdout_dir,
                    &err,
                    &rounds_history,
                    max_rounds,
                    config_rounds_used,
                );
                attach_holdout_verdict(
                    &mut report,
                    Some(holdout_verdict_from_error(
                        &hseal.holdout_dir,
                        &HoldoutValidationError::Tampered(err),
                        min_holdout_cases,
                    )),
                );
                return Ok(report);
            }
        }
    }
    let baseline_score = incumbent_outcome
        .report
        .get("score")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let skill_id = incumbent_outcome
        .report
        .get("skillId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let ledger_prior = read_ledger_rounds_used(
        config.ledger_path.as_deref(),
        &skill_id,
        &seal.digest_sha256,
    )?;
    let prior_rounds_used = config_rounds_used.max(ledger_prior);

    if incumbent_outcome
        .report
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let baseline_regrade = run_regrade_gate(
            &incumbent_outcome.report,
            &mut regrader,
            config.regrade_traces_dir.as_deref(),
            "baseline.json",
            &incumbent_path,
            &seal.benchmark_doc,
        )?;
        if baseline_regrade.enforced && !baseline_regrade.passed {
            let restored = restore_original_skill(
                &initial_skill_md_path,
                &original_skill_bytes,
                &original_bundle_sha256,
            )?;
            let mut report = json!({
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_ESCALATE_STEP_BACK,
                "exitCode": EXIT_ESCALATE_STEP_BACK,
                "maxRounds": max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": 0,
                "cumulativeRoundsUsed": prior_rounds_used,
                "paidLlmCalls": 0,
                "patchAllowed": false,
                "nextAction": baseline_regrade.reason,
                "benchmarkPath": seal.benchmark_path.display().to_string(),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentSkillPath": incumbent_path.display().to_string(),
                "restoredOriginalSkill": true,
                "skillFileOverwrittenAndRestored": restored,
                "originalBundleSha256": original_bundle_sha256,
                "incumbent": incumbent_outcome.report,
                "regradeConsistency": baseline_regrade.to_json(),
                "rounds": rounds_history,
            });
            attach_saturation(&mut report, &incumbent_outcome.report);
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }
        if baseline_has_infra_noise {
            let mut report = json!({
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_ESCALATE_STEP_BACK,
                "exitCode": EXIT_ESCALATE_STEP_BACK,
                "maxRounds": max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": 0,
                "cumulativeRoundsUsed": prior_rounds_used,
                "paidLlmCalls": 0,
                "patchAllowed": false,
                "nextAction": BUCKET_INFRA_NOISE,
                "benchmarkPath": seal.benchmark_path.display().to_string(),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentSkillPath": incumbent_path.display().to_string(),
                "incumbent": incumbent_outcome.report,
                "baselineInfraNoise": baseline_infra_noise.to_json(),
                "regradeConsistency": baseline_regrade.to_json(),
                "rounds": rounds_history,
            });
            attach_saturation(&mut report, &incumbent_outcome.report);
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }
        let mut holdout_verdict = None;
        let mut holdout_passed = true;
        if let Some(ref hseal) = holdout_seal {
            match verify_and_evaluate_holdout(&incumbent_path, hseal, min_holdout_cases) {
                Ok((hv, ok, _score)) => {
                    holdout_verdict = Some(hv);
                    holdout_passed = ok;
                }
                Err(err) => {
                    let mut report = tampered_report(
                        &incumbent_path,
                        &hseal.holdout_dir,
                        &err,
                        &rounds_history,
                        max_rounds,
                        prior_rounds_used,
                    );
                    attach_holdout_verdict(
                        &mut report,
                        Some(holdout_verdict_from_error(
                            &hseal.holdout_dir,
                            &HoldoutValidationError::Tampered(err),
                            min_holdout_cases,
                        )),
                    );
                    return Ok(report);
                }
            }
        }
        let mut report = if holdout_passed {
            json!({
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_PASS,
                "exitCode": EXIT_OK,
                "maxRounds": max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": 0,
                "cumulativeRoundsUsed": prior_rounds_used,
                "paidLlmCalls": 0,
                "patchAllowed": true,
                "benchmarkPath": seal.benchmark_path.display().to_string(),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentSkillPath": incumbent_path.display().to_string(),
                "incumbent": incumbent_outcome.report,
                "regradeConsistency": baseline_regrade.to_json(),
                "rounds": rounds_history,
            })
        } else {
            json!({
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_ESCALATE_STEP_BACK,
                "exitCode": EXIT_ESCALATE_STEP_BACK,
                "maxRounds": max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": 0,
                "cumulativeRoundsUsed": prior_rounds_used,
                "paidLlmCalls": 0,
                "patchAllowed": false,
                "nextAction": "holdout_failed_do_not_promote",
                "benchmarkPath": seal.benchmark_path.display().to_string(),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentSkillPath": incumbent_path.display().to_string(),
                "incumbent": incumbent_outcome.report,
                "regradeConsistency": baseline_regrade.to_json(),
                "rounds": rounds_history,
            })
        };
        attach_saturation(&mut report, &incumbent_outcome.report);
        attach_holdout_verdict(&mut report, holdout_verdict);
        return Ok(report);
    }

    let has_arch_gap = incumbent_outcome
        .report
        .get("taxonomySummary")
        .and_then(|s| s.get("hasArchOrCiGap"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if has_arch_gap {
        let mut report = arch_gap_report(
            &incumbent_outcome.report,
            &seal.benchmark_path,
            &seal,
            &rounds_history,
            max_rounds,
            &incumbent_outcome.failure_objects,
            prior_rounds_used,
        );
        attach_saturation(&mut report, &incumbent_outcome.report);
        return Ok(finalize_non_pass_with_holdout(
            report,
            &incumbent_path,
            holdout_seal.as_ref(),
            min_holdout_cases,
            &rounds_history,
            max_rounds,
            prior_rounds_used,
        ));
    }

    let patch_allowed = incumbent_outcome
        .report
        .get("patchAllowed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !patch_allowed {
        let mut report = json!({
            "schemaVersion": SCHEMA_VERSION,
            "verdict": VERDICT_ESCALATE_STEP_BACK,
            "exitCode": EXIT_ESCALATE_STEP_BACK,
            "maxRounds": max_rounds,
            "hardMaxRoundsCap": MAX_HILL_ROUNDS,
            "priorRoundsUsed": prior_rounds_used,
            "roundsExecuted": 0,
            "cumulativeRoundsUsed": prior_rounds_used,
            "paidLlmCalls": 0,
            "patchAllowed": false,
            "nextAction": "fix_eval_rubric_before_patching_skill",
            "benchmarkPath": seal.benchmark_path.display().to_string(),
            "benchmarkSha256": seal.digest_sha256,
            "baselineScore": baseline_score,
            "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
            "incumbentSkillPath": incumbent_path.display().to_string(),
            "incumbent": incumbent_outcome.report,
            "rounds": rounds_history,
        });
        attach_saturation(&mut report, &incumbent_outcome.report);
        return Ok(finalize_non_pass_with_holdout(
            report,
            &incumbent_path,
            holdout_seal.as_ref(),
            min_holdout_cases,
            &rounds_history,
            max_rounds,
            prior_rounds_used,
        ));
    }

    let remaining_rounds = MAX_HILL_ROUNDS.saturating_sub(prior_rounds_used);
    if remaining_rounds == 0 {
        write_ledger_rounds_used(
            config.ledger_path.as_deref(),
            &skill_id,
            &seal.digest_sha256,
            prior_rounds_used,
            VERDICT_ESCALATE_STEP_BACK,
        )?;
        let mut report = json!({
            "schemaVersion": SCHEMA_VERSION,
            "verdict": VERDICT_ESCALATE_STEP_BACK,
            "exitCode": EXIT_ESCALATE_STEP_BACK,
            "maxRounds": max_rounds,
            "hardMaxRoundsCap": MAX_HILL_ROUNDS,
            "priorRoundsUsed": prior_rounds_used,
            "roundsExecuted": 0,
            "cumulativeRoundsUsed": prior_rounds_used,
            "paidLlmCalls": 0,
            "patchAllowed": false,
            "nextAction": "step_back_and_reconsider_approach",
            "benchmarkPath": seal.benchmark_path.display().to_string(),
            "benchmarkSha256": seal.digest_sha256,
            "baselineScore": baseline_score,
            "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
            "incumbentSkillPath": incumbent_path.display().to_string(),
            "incumbent": incumbent_outcome.report,
            "rounds": rounds_history,
        });
        attach_saturation(&mut report, &incumbent_outcome.report);
        return Ok(finalize_non_pass_with_holdout(
            report,
            &incumbent_path,
            holdout_seal.as_ref(),
            min_holdout_cases,
            &rounds_history,
            max_rounds,
            prior_rounds_used,
        ));
    }

    let mut spent_usd = 0.0_f64;
    let bounded_limit = max_rounds.min(remaining_rounds);
    let mut consecutive_stalls = 0usize;
    let mut saw_infra_noise_in_stall = false;
    let mut saw_grader_inconsistent_in_stall = false;
    let mut saw_saturation_in_stall = false;
    let mut saw_stale_model_prior_flag = false;

    for round_number in 1..=bounded_limit {
        if let Err(err) = verify_benchmark_seal(&seal) {
            let report = tampered_report(
                &incumbent_path,
                &seal.benchmark_path,
                &err,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            );
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }

        let proposal = proposer
            .as_mut()
            .and_then(|p| p(round_number, &incumbent_outcome.report));

        if let Err(err) = verify_benchmark_seal(&seal) {
            let report = tampered_report(
                &incumbent_path,
                &seal.benchmark_path,
                &err,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            );
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }

        let Some(proposal) = proposal else {
            consecutive_stalls += 1;
            saw_infra_noise_in_stall |= baseline_has_infra_noise;
            rounds_history.push(json!({
                "round": round_number,
                "cumulativeRound": prior_rounds_used + round_number,
                "decision": "no_candidate",
                "accepted": false,
                "reason": "proposer_returned_no_candidate",
                "incumbentScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
            }));
            continue;
        };

        if config.budget_usd > 0.0 && (spent_usd + proposal.estimated_cost_usd) > config.budget_usd
        {
            let restored_last = restore_original_skill(
                &last_accepted_skill_path,
                &last_accepted_skill_bytes,
                &last_accepted_bundle_sha256,
            )?;
            let early_train_score = incumbent_outcome
                .report
                .get("score")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let mut early_holdout_verdict = None;
            let mut early_overfit_verdict = None;
            if let Some(ref hseal) = holdout_seal
                && early_train_score > baseline_score
            {
                match check_holdout_overfit(
                    &incumbent_path,
                    hseal,
                    min_holdout_cases,
                    baseline_score,
                    early_train_score,
                    baseline_holdout_score,
                ) {
                    Ok((hv, _ok, ov)) => {
                        if ov.should_revert {
                            let restored = restore_original_skill(
                                &initial_skill_md_path,
                                &original_skill_bytes,
                                &original_bundle_sha256,
                            )?;
                            let cumulative_now = prior_rounds_used + rounds_history.len();
                            write_ledger_rounds_used(
                                config.ledger_path.as_deref(),
                                &skill_id,
                                &seal.digest_sha256,
                                cumulative_now,
                                VERDICT_REVERTED_OVERFIT,
                            )?;
                            let mut report = reverted_overfit_report(RevertedOverfitReport {
                                seal: &seal,
                                initial_incumbent_path: &initial_incumbent_path,
                                initial_incumbent_report: &initial_incumbent_report,
                                original_bundle_sha256: &original_bundle_sha256,
                                overwritten_and_restored: restored,
                                baseline_score,
                                candidate_train_score: early_train_score,
                                overfit_json: ov.to_json(),
                                holdout_verdict: hv,
                                rounds_history: &mut rounds_history,
                                max_rounds,
                                prior_rounds_used,
                                spent_usd,
                            });
                            if let Some(obj) = report.as_object_mut() {
                                obj.insert("budgetUsd".to_string(), json!(config.budget_usd));
                                obj.insert(
                                    "attemptedCostUsd".to_string(),
                                    json!(proposal.estimated_cost_usd),
                                );
                            }
                            return Ok(report);
                        }
                        early_holdout_verdict = Some(hv);
                        early_overfit_verdict = Some(ov);
                    }
                    Err(err) => {
                        let mut report = tampered_report(
                            &incumbent_path,
                            &hseal.holdout_dir,
                            &err,
                            &rounds_history,
                            max_rounds,
                            prior_rounds_used,
                        );
                        attach_holdout_verdict(
                            &mut report,
                            Some(holdout_verdict_from_error(
                                &hseal.holdout_dir,
                                &HoldoutValidationError::Tampered(err),
                                min_holdout_cases,
                            )),
                        );
                        return Ok(report);
                    }
                }
            }
            let cumulative_now = prior_rounds_used + rounds_history.len();
            write_ledger_rounds_used(
                config.ledger_path.as_deref(),
                &skill_id,
                &seal.digest_sha256,
                cumulative_now,
                VERDICT_BUDGET_EXCEEDED,
            )?;
            let mut report = json!({
                "schemaVersion": SCHEMA_VERSION,
                "verdict": VERDICT_BUDGET_EXCEEDED,
                "exitCode": EXIT_BUDGET_EXCEEDED,
                "maxRounds": max_rounds,
                "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                "priorRoundsUsed": prior_rounds_used,
                "roundsExecuted": rounds_history.len(),
                "cumulativeRoundsUsed": cumulative_now,
                "paidLlmCalls": 0,
                "spentUsd": round_decimals(spent_usd, 6),
                "budgetUsd": config.budget_usd,
                "attemptedCostUsd": proposal.estimated_cost_usd,
                "benchmarkPath": seal.benchmark_path.display().to_string(),
                "benchmarkSha256": seal.digest_sha256,
                "baselineScore": baseline_score,
                "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentSkillPath": incumbent_path.display().to_string(),
                "skillFileOverwrittenAndRestored": restored_last,
                "incumbent": incumbent_outcome.report,
                "rounds": rounds_history,
            });
            attach_saturation(&mut report, &incumbent_outcome.report);
            if let Some(ref ov) = early_overfit_verdict
                && let Some(obj) = report.as_object_mut()
            {
                obj.insert("overfitVerdict".to_string(), ov.to_json());
            }
            if early_holdout_verdict.is_some() {
                attach_holdout_verdict(&mut report, early_holdout_verdict);
                return Ok(report);
            }
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }

        spent_usd += proposal.estimated_cost_usd;
        let candidate_traces = proposal.traces.as_ref().or(baseline_traces);
        let candidate_cost_res =
            extract_cost_metrics_with_cases_mode(proposal.traces.as_ref(), cost_parity_required);
        let (candidate_cost, candidate_cost_invalid) = match candidate_cost_res {
            Ok(m) => (m, false),
            Err(err) => {
                if cost_parity_required {
                    return Err(err);
                }
                (ExtractedCostMetrics::default(), true)
            }
        };
        let candidate_trial_res =
            extract_trial_scores_mode(proposal.traces.as_ref(), noise_floor_requested);
        let (candidate_trial_scores, candidate_trial_invalid) = match candidate_trial_res {
            Ok(s) => (s, false),
            Err(err) => {
                if noise_floor_requested {
                    return Err(err);
                }
                (Vec::new(), true)
            }
        };
        let candidate_outcome = evaluate_skill_bundle(
            &proposal.skill_path,
            Some(&seal.benchmark_doc),
            candidate_traces,
        )?;

        if let Err(err) = verify_benchmark_seal(&seal) {
            let report = tampered_report(
                &incumbent_path,
                &seal.benchmark_path,
                &err,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            );
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }

        let cand_arch_gap = candidate_outcome
            .report
            .get("taxonomySummary")
            .and_then(|s| s.get("hasArchOrCiGap"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if cand_arch_gap {
            let restored_last = restore_original_skill(
                &last_accepted_skill_path,
                &last_accepted_skill_bytes,
                &last_accepted_bundle_sha256,
            )?;
            rounds_history.push(json!({
                "round": round_number,
                "cumulativeRound": prior_rounds_used + round_number,
                "candidateSkillPath": proposal.skill_path.display().to_string(),
                "candidateScore": candidate_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "incumbentScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                "decision": "discard_and_halt",
                "accepted": false,
                "reason": "candidate_triggered_arch_or_ci_gap",
                "skillFileOverwrittenAndRestored": restored_last,
            }));
            write_ledger_rounds_used(
                config.ledger_path.as_deref(),
                &skill_id,
                &seal.digest_sha256,
                prior_rounds_used + rounds_history.len(),
                VERDICT_BLOCKED_ARCH_GAP,
            )?;
            let mut report = arch_gap_report(
                &incumbent_outcome.report,
                &seal.benchmark_path,
                &seal,
                &rounds_history,
                max_rounds,
                &candidate_outcome.failure_objects,
                prior_rounds_used,
            );
            attach_saturation(&mut report, &incumbent_outcome.report);
            return Ok(finalize_non_pass_with_holdout(
                report,
                &incumbent_path,
                holdout_seal.as_ref(),
                min_holdout_cases,
                &rounds_history,
                max_rounds,
                prior_rounds_used,
            ));
        }

        let (mut improved, mut reason) =
            is_strict_monotonic_improvement(&incumbent_outcome.report, &candidate_outcome.report);
        let inc_score = incumbent_outcome
            .report
            .get("score")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let cand_score = candidate_outcome
            .report
            .get("score")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let score_delta = cand_score - inc_score;

        let noise_floor_verdict = if candidate_trial_invalid {
            Some(invalid_noise_floor_public_verdict(
                score_delta,
                config.min_delta,
                config.noise_floor_multiplier,
            ))
        } else if improved {
            evaluate_noise_floor(
                score_delta,
                &incumbent_trial_scores,
                &candidate_trial_scores,
                config.min_delta,
                config.noise_floor_multiplier,
            )
        } else {
            None
        };
        if let Some(ref nf) = noise_floor_verdict
            && !nf.passed
        {
            improved = false;
            reason = nf.reason.to_string();
        }

        let cost_parity_verdict = if candidate_cost_invalid {
            Some(invalid_cost_parity_public_verdict(
                config.max_cost_ratio,
                &baseline_cost.metrics,
                &EvalCostMetrics::default(),
            ))
        } else if improved {
            evaluate_cost_parity_with_cases(
                &baseline_cost,
                &candidate_cost,
                config.max_cost_ratio,
                cost_parity_required,
            )
        } else {
            None
        };
        if let Some(ref cp) = cost_parity_verdict
            && !cp.passed
        {
            improved = false;
            reason = cp.reason.to_string();
        }

        let round_regrade_file = format!("round-{round_number}.json");
        let regrade_verdict = run_regrade_gate(
            &candidate_outcome.report,
            &mut regrader,
            config.regrade_traces_dir.as_deref(),
            &round_regrade_file,
            &proposal.skill_path,
            &seal.benchmark_doc,
        )?;
        let regrade_failed = regrade_verdict.enforced && !regrade_verdict.passed;
        if regrade_failed {
            improved = false;
            reason = regrade_verdict.reason.to_string();
        }

        let infra_noise =
            classify_effective_eval_outcomes(Some(&seal.benchmark_doc), candidate_traces);
        let cand_has_infra_noise = infra_noise.infra_noise_count > 0;
        let has_infra_noise = cand_has_infra_noise || baseline_has_infra_noise;
        let stale_prior_flag = extract_stale_model_prior_flag(candidate_traces);
        if has_infra_noise && (improved || reason.starts_with("no_strict_score_improvement")) {
            improved = false;
            reason = BUCKET_INFRA_NOISE.to_string();
        }
        let restored_last = if !improved {
            restore_original_skill(
                &last_accepted_skill_path,
                &last_accepted_skill_bytes,
                &last_accepted_bundle_sha256,
            )?
        } else {
            false
        };

        let mut round_entry = json!({
            "round": round_number,
            "cumulativeRound": prior_rounds_used + round_number,
            "candidateSkillPath": proposal.skill_path.display().to_string(),
            "description": proposal.description,
            "incumbentScoreBefore": inc_score,
            "candidateScore": cand_score,
            "scoreDelta": round_decimals(score_delta, 4),
            "decision": if improved { "keep" } else { "discard" },
            "accepted": improved,
            "reason": reason,
            "shouldMutateSkill": !has_infra_noise && !regrade_failed,
            "candidatePassed": candidate_outcome.report.get("passed").cloned().unwrap_or(json!(false)),
            "taxonomySummary": candidate_outcome.report.get("taxonomySummary").cloned().unwrap_or(Value::Null),
            "regradeConsistency": regrade_verdict.to_json(),
        });
        let cand_saturated = attach_saturation(&mut round_entry, &candidate_outcome.report);
        if let Some(obj) = round_entry.as_object_mut() {
            if restored_last {
                obj.insert("skillFileOverwrittenAndRestored".to_string(), json!(true));
            }
            if !improved {
                let failure_bucket = if has_infra_noise {
                    BUCKET_INFRA_NOISE
                } else {
                    BUCKET_MODEL_QUALITY
                };
                obj.insert("failureBucket".to_string(), json!(failure_bucket));
            }
            if let Some(ref nf) = noise_floor_verdict {
                obj.insert("noiseFloor".to_string(), nf.to_json());
            }
            if let Some(ref cp) = cost_parity_verdict {
                obj.insert("costParity".to_string(), cp.to_json());
            }
            if cand_has_infra_noise {
                obj.insert("infraNoise".to_string(), infra_noise.to_json());
            }
            if baseline_has_infra_noise {
                obj.insert(
                    "baselineInfraNoise".to_string(),
                    baseline_infra_noise.to_json(),
                );
            }
            if cand_saturated {
                obj.insert("shouldMutateSkill".to_string(), json!(false));
            }
        }
        if improved {
            consecutive_stalls = 0;
            saw_infra_noise_in_stall = false;
            saw_grader_inconsistent_in_stall = false;
            saw_saturation_in_stall = false;
            saw_stale_model_prior_flag = false;
        } else {
            consecutive_stalls += 1;
            saw_infra_noise_in_stall |= has_infra_noise;
            saw_grader_inconsistent_in_stall |= regrade_failed;
            saw_saturation_in_stall |= cand_saturated && !has_infra_noise && !regrade_failed;
            saw_stale_model_prior_flag |= stale_prior_flag;
        }
        rounds_history.push(round_entry);

        if improved {
            let cand_md_path = resolve_skill_md_path(&proposal.skill_path)?;
            last_accepted_skill_bytes = fs::read(&cand_md_path).map_err(|err| {
                format!(
                    "Failed to snapshot accepted skill {}: {err}",
                    cand_md_path.display()
                )
            })?;
            last_accepted_bundle_sha256 = candidate_outcome
                .report
                .get("bundleSha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            last_accepted_skill_path = cand_md_path;
            incumbent_outcome = candidate_outcome;
            incumbent_path = proposal.skill_path;
            if candidate_trial_scores.len() >= 2 {
                incumbent_trial_scores = candidate_trial_scores;
            }
            if incumbent_outcome
                .report
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let mut holdout_verdict = None;
                let mut holdout_passed = true;
                let mut overfit_verdict = None;
                let cand_train_score = incumbent_outcome
                    .report
                    .get("score")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if let Some(ref hseal) = holdout_seal {
                    match check_holdout_overfit(
                        &incumbent_path,
                        hseal,
                        min_holdout_cases,
                        baseline_score,
                        cand_train_score,
                        baseline_holdout_score,
                    ) {
                        Ok((hv, ok, ov)) => {
                            holdout_verdict = Some(hv);
                            holdout_passed = ok;
                            overfit_verdict = Some(ov);
                        }
                        Err(err) => {
                            let mut report = tampered_report(
                                &incumbent_path,
                                &hseal.holdout_dir,
                                &err,
                                &rounds_history,
                                max_rounds,
                                prior_rounds_used,
                            );
                            attach_holdout_verdict(
                                &mut report,
                                Some(holdout_verdict_from_error(
                                    &hseal.holdout_dir,
                                    &HoldoutValidationError::Tampered(err),
                                    min_holdout_cases,
                                )),
                            );
                            return Ok(report);
                        }
                    }
                }
                if let Some(ref ov) = overfit_verdict
                    && ov.should_revert
                {
                    let restored = restore_original_skill(
                        &initial_skill_md_path,
                        &original_skill_bytes,
                        &original_bundle_sha256,
                    )?;
                    let cumulative_now = prior_rounds_used + rounds_history.len();
                    write_ledger_rounds_used(
                        config.ledger_path.as_deref(),
                        &skill_id,
                        &seal.digest_sha256,
                        cumulative_now,
                        VERDICT_REVERTED_OVERFIT,
                    )?;
                    let report = reverted_overfit_report(RevertedOverfitReport {
                        seal: &seal,
                        initial_incumbent_path: &initial_incumbent_path,
                        initial_incumbent_report: &initial_incumbent_report,
                        original_bundle_sha256: &original_bundle_sha256,
                        overwritten_and_restored: restored,
                        baseline_score,
                        candidate_train_score: cand_train_score,
                        overfit_json: ov.to_json(),
                        holdout_verdict: holdout_verdict.unwrap_or(Value::Null),
                        rounds_history: &mut rounds_history,
                        max_rounds,
                        prior_rounds_used,
                        spent_usd,
                    });
                    return Ok(report);
                }
                let cumulative_now = prior_rounds_used + rounds_history.len();
                let (verdict, exit_code) = if holdout_passed {
                    (VERDICT_PASS, EXIT_OK)
                } else {
                    (VERDICT_ESCALATE_STEP_BACK, EXIT_ESCALATE_STEP_BACK)
                };
                write_ledger_rounds_used(
                    config.ledger_path.as_deref(),
                    &skill_id,
                    &seal.digest_sha256,
                    cumulative_now,
                    verdict,
                )?;
                let mut report = json!({
                    "schemaVersion": SCHEMA_VERSION,
                    "verdict": verdict,
                    "exitCode": exit_code,
                    "maxRounds": max_rounds,
                    "hardMaxRoundsCap": MAX_HILL_ROUNDS,
                    "priorRoundsUsed": prior_rounds_used,
                    "roundsExecuted": rounds_history.len(),
                    "cumulativeRoundsUsed": cumulative_now,
                    "paidLlmCalls": 0,
                    "patchAllowed": holdout_passed,
                    "spentUsd": round_decimals(spent_usd, 6),
                    "benchmarkPath": seal.benchmark_path.display().to_string(),
                    "benchmarkSha256": seal.digest_sha256,
                    "baselineScore": baseline_score,
                    "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
                    "incumbentSkillPath": incumbent_path.display().to_string(),
                    "incumbent": incumbent_outcome.report,
                    "rounds": rounds_history,
                });
                if !holdout_passed && let Some(obj) = report.as_object_mut() {
                    obj.insert(
                        "nextAction".to_string(),
                        json!("holdout_failed_do_not_promote"),
                    );
                }
                if let Some(ref ov) = overfit_verdict
                    && let Some(obj) = report.as_object_mut()
                {
                    obj.insert("overfitVerdict".to_string(), ov.to_json());
                }
                attach_saturation(&mut report, &incumbent_outcome.report);
                attach_holdout_verdict(&mut report, holdout_verdict);
                return Ok(report);
            }
        }
    }

    let final_train_score = incumbent_outcome
        .report
        .get("score")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let final_saturated = compute_benchmark_case_pass_rate(&incumbent_outcome.report)
        .is_some_and(|rate| evaluate_saturation(rate, None).saturated);
    let stall_diagnosis = classify_stall_root_causes(&StallSignals {
        consecutive_stalls,
        has_infra_noise: saw_infra_noise_in_stall,
        saturated: saw_saturation_in_stall || final_saturated,
        grader_inconsistent: saw_grader_inconsistent_in_stall,
        stale_model_prior_detected: saw_stale_model_prior_flag,
        non_edit_stall_threshold: DEFAULT_STALL_THRESHOLD,
    });
    let mut exhaust_holdout_verdict = None;
    let mut exhaust_overfit_verdict = None;
    if let Some(ref hseal) = holdout_seal
        && final_train_score > baseline_score
    {
        match check_holdout_overfit(
            &incumbent_path,
            hseal,
            min_holdout_cases,
            baseline_score,
            final_train_score,
            baseline_holdout_score,
        ) {
            Ok((hv, _ok, ov)) => {
                if ov.should_revert {
                    let restored = restore_original_skill(
                        &initial_skill_md_path,
                        &original_skill_bytes,
                        &original_bundle_sha256,
                    )?;
                    let cumulative_final = prior_rounds_used + rounds_history.len();
                    write_ledger_rounds_used(
                        config.ledger_path.as_deref(),
                        &skill_id,
                        &seal.digest_sha256,
                        cumulative_final,
                        VERDICT_REVERTED_OVERFIT,
                    )?;
                    let mut report = reverted_overfit_report(RevertedOverfitReport {
                        seal: &seal,
                        initial_incumbent_path: &initial_incumbent_path,
                        initial_incumbent_report: &initial_incumbent_report,
                        original_bundle_sha256: &original_bundle_sha256,
                        overwritten_and_restored: restored,
                        baseline_score,
                        candidate_train_score: final_train_score,
                        overfit_json: ov.to_json(),
                        holdout_verdict: hv,
                        rounds_history: &mut rounds_history,
                        max_rounds,
                        prior_rounds_used,
                        spent_usd,
                    });
                    if let Some(obj) = report.as_object_mut() {
                        obj.insert("stallDiagnosis".to_string(), stall_diagnosis.to_json());
                    }
                    return Ok(report);
                }
                exhaust_holdout_verdict = Some(hv);
                exhaust_overfit_verdict = Some(ov);
            }
            Err(err) => {
                let mut report = tampered_report(
                    &incumbent_path,
                    &hseal.holdout_dir,
                    &err,
                    &rounds_history,
                    max_rounds,
                    prior_rounds_used,
                );
                attach_holdout_verdict(
                    &mut report,
                    Some(holdout_verdict_from_error(
                        &hseal.holdout_dir,
                        &HoldoutValidationError::Tampered(err),
                        min_holdout_cases,
                    )),
                );
                return Ok(report);
            }
        }
    }

    let cumulative_final = prior_rounds_used + rounds_history.len();
    write_ledger_rounds_used(
        config.ledger_path.as_deref(),
        &skill_id,
        &seal.digest_sha256,
        cumulative_final,
        VERDICT_ESCALATE_STEP_BACK,
    )?;
    let mut report = json!({
        "schemaVersion": SCHEMA_VERSION,
        "verdict": VERDICT_ESCALATE_STEP_BACK,
        "exitCode": EXIT_ESCALATE_STEP_BACK,
        "maxRounds": max_rounds,
        "hardMaxRoundsCap": MAX_HILL_ROUNDS,
        "priorRoundsUsed": prior_rounds_used,
        "roundsExecuted": rounds_history.len(),
        "cumulativeRoundsUsed": cumulative_final,
        "paidLlmCalls": 0,
        "patchAllowed": false,
        "nextAction": "step_back_and_reconsider_approach",
        "spentUsd": round_decimals(spent_usd, 6),
        "benchmarkPath": seal.benchmark_path.display().to_string(),
        "benchmarkSha256": seal.digest_sha256,
        "baselineScore": baseline_score,
        "finalScore": incumbent_outcome.report.get("score").cloned().unwrap_or(json!(0.0)),
        "incumbentSkillPath": incumbent_path.display().to_string(),
        "incumbent": incumbent_outcome.report,
        "stallDiagnosis": stall_diagnosis.to_json(),
        "rounds": rounds_history,
    });
    if let Some(ref ov) = exhaust_overfit_verdict
        && let Some(obj) = report.as_object_mut()
    {
        obj.insert("overfitVerdict".to_string(), ov.to_json());
    }
    attach_saturation(&mut report, &incumbent_outcome.report);
    if exhaust_holdout_verdict.is_some() {
        attach_holdout_verdict(&mut report, exhaust_holdout_verdict);
        return Ok(report);
    }
    Ok(finalize_non_pass_with_holdout(
        report,
        &incumbent_path,
        holdout_seal.as_ref(),
        min_holdout_cases,
        &rounds_history,
        max_rounds,
        prior_rounds_used,
    ))
}
