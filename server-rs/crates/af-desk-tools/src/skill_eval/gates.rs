use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::eval_golden::round_decimals;

use super::constants::{
    BUCKET_INFRA_NOISE, BUCKET_MODEL_QUALITY, DEFAULT_MAX_COST_RATIO,
    DEFAULT_NOISE_FLOOR_MULTIPLIER, DEFAULT_STALL_THRESHOLD, REASON_BELOW_NOISE_FLOOR,
    REASON_COST_PARITY_DATA_MISSING, REASON_COST_PARITY_EXCEEDED, REASON_COST_PARITY_INVALID_INPUT,
    REASON_COST_PARITY_OK, REASON_GRADER_CONSISTENT, REASON_GRADER_EMPTY,
    REASON_GRADER_INCONSISTENT, REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS,
    REASON_NOISE_FLOOR_INVALID_INPUT, REASON_NOISE_FLOOR_OK, REASON_OVERFIT_INVALID_INPUT,
    REASON_OVERFIT_NONE, REASON_OVERFIT_REVERTED, REASON_REGRADE_NOT_PROVIDED,
    RECOMMENDATION_SHIFT_TO_COST_LATENCY, SATURATION_PASS_RATE_THRESHOLD,
    STALL_ROOT_CAUSE_GRADER_INCONSISTENT, STALL_ROOT_CAUSE_INFRA_NOISE,
    STALL_ROOT_CAUSE_SATURATION, STALL_ROOT_CAUSE_STALE_MODEL_PRIOR, STALL_ROOT_CAUSE_UNEXPLAINED,
    VERDICT_PASS, VERDICT_REVERTED_OVERFIT, WARNING_SATURATED_SHIFT_TO_COST_LATENCY,
};
use super::evaluator::{evaluate_skill_bundle, extract_trace_cases_map, load_json_object};

const FLOAT_EPS: f64 = 1e-9;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalCostMetrics {
    #[serde(default, alias = "total_tokens")]
    pub total_tokens: Option<f64>,
    #[serde(default, alias = "cost_usd")]
    pub cost_usd: Option<f64>,
}

impl EvalCostMetrics {
    pub fn has_any(&self) -> bool {
        self.total_tokens.is_some() || self.cost_usd.is_some()
    }

    pub fn has_invalid(&self) -> bool {
        self.total_tokens.is_some_and(|v| !v.is_finite() || v < 0.0)
            || self.cost_usd.is_some_and(|v| !v.is_finite() || v < 0.0)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "totalTokens": self.total_tokens.filter(|v| v.is_finite()).map(|v| round_decimals(v, 4)),
            "costUsd": self.cost_usd.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedCostMetrics {
    pub metrics: EvalCostMetrics,
    pub case_ids: Option<BTreeSet<String>>,
    pub invalid_case_entry: bool,
}

impl ExtractedCostMetrics {
    pub fn has_any(&self) -> bool {
        self.metrics.has_any()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CostParityVerdict {
    pub enforced: bool,
    pub passed: bool,
    pub reason: &'static str,
    pub max_cost_ratio: f64,
    pub token_ratio: Option<f64>,
    pub token_ratio_infinite: bool,
    pub cost_usd_ratio: Option<f64>,
    pub cost_usd_ratio_infinite: bool,
    pub baseline_total_tokens: Option<f64>,
    pub candidate_total_tokens: Option<f64>,
    pub baseline_cost_usd: Option<f64>,
    pub candidate_cost_usd: Option<f64>,
}

impl CostParityVerdict {
    pub fn to_json(&self) -> Value {
        json!({
            "enforced": self.enforced,
            "passed": self.passed,
            "reason": self.reason,
            "maxCostRatio": self.max_cost_ratio.is_finite().then(|| round_decimals(self.max_cost_ratio, 6)),
            "tokenRatio": self.token_ratio.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
            "tokenRatioInfinite": self.token_ratio_infinite,
            "costUsdRatio": self.cost_usd_ratio.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
            "costUsdRatioInfinite": self.cost_usd_ratio_infinite,
            "baselineTotalTokens": self.baseline_total_tokens.filter(|v| v.is_finite()).map(|v| round_decimals(v, 4)),
            "candidateTotalTokens": self.candidate_total_tokens.filter(|v| v.is_finite()).map(|v| round_decimals(v, 4)),
            "baselineCostUsd": self.baseline_cost_usd.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
            "candidateCostUsd": self.candidate_cost_usd.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoiseFloorStats {
    pub count: usize,
    pub mean: f64,
    pub stddev: f64,
    pub iqr: f64,
}

impl NoiseFloorStats {
    pub fn to_json(&self) -> Value {
        json!({
            "count": self.count,
            "mean": round_decimals(self.mean, 6),
            "stddev": round_decimals(self.stddev, 6),
            "iqr": round_decimals(self.iqr, 6),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoiseFloorVerdict {
    pub enforced: bool,
    pub passed: bool,
    pub reason: &'static str,
    pub score_delta: f64,
    pub trial_mean_delta: Option<f64>,
    pub required_delta: f64,
    pub min_delta: f64,
    pub multiplier: f64,
    pub baseline_noise: f64,
    pub baseline_stats: Option<NoiseFloorStats>,
    pub candidate_stats: Option<NoiseFloorStats>,
}

impl NoiseFloorVerdict {
    pub fn to_json(&self) -> Value {
        json!({
            "enforced": self.enforced,
            "passed": self.passed,
            "reason": self.reason,
            "scoreDelta": self.score_delta.is_finite().then(|| round_decimals(self.score_delta, 6)),
            "trialMeanDelta": self.trial_mean_delta.filter(|v| v.is_finite()).map(|v| round_decimals(v, 6)),
            "requiredDelta": self.required_delta.is_finite().then(|| round_decimals(self.required_delta, 6)),
            "minDelta": self.min_delta.is_finite().then(|| round_decimals(self.min_delta, 6)),
            "multiplier": self.multiplier.is_finite().then(|| round_decimals(self.multiplier, 6)),
            "baselineNoise": self.baseline_noise.is_finite().then(|| round_decimals(self.baseline_noise, 6)),
            "baselineStats": self.baseline_stats.as_ref().map(NoiseFloorStats::to_json),
            "candidateStats": self.candidate_stats.as_ref().map(NoiseFloorStats::to_json),
        })
    }
}

pub fn validate_cost_ratio(ratio: f64) -> Result<(), String> {
    if !ratio.is_finite() || ratio <= 0.0 {
        return Err(format!(
            "max_cost_ratio must be finite and > 0; got {ratio}"
        ));
    }
    Ok(())
}

pub fn validate_min_delta(delta: f64) -> Result<(), String> {
    if !delta.is_finite() || delta < 0.0 {
        return Err(format!("min_delta must be finite and >= 0; got {delta}"));
    }
    Ok(())
}

pub fn validate_noise_floor_multiplier(multiplier: f64) -> Result<(), String> {
    if !multiplier.is_finite() || multiplier < 0.0 {
        return Err(format!(
            "noise_floor_multiplier must be finite and >= 0; got {multiplier}"
        ));
    }
    Ok(())
}

fn parse_non_negative_f64_mode(
    value: &Value,
    field: &str,
    strict: bool,
) -> Result<Option<f64>, String> {
    let Some(num) = value.as_f64() else {
        return if strict {
            Err(format!("Invalid numeric value for '{field}'"))
        } else {
            Ok(None)
        };
    };
    if !num.is_finite() || num < 0.0 {
        return Err(format!("'{field}' must be finite and >= 0; got {num}"));
    }
    Ok(Some(num))
}

fn lookup_field<'a>(obj: &'a Value, keys: &[&str]) -> Option<(&'static str, &'a Value)> {
    for &key in keys {
        if let Some(val) = obj.get(key)
            && !val.is_null()
        {
            return Some((
                match key {
                    "totalTokens" => "totalTokens",
                    "total_tokens" => "total_tokens",
                    "tokens" => "tokens",
                    "costUsd" => "costUsd",
                    _ => "cost_usd",
                },
                val,
            ));
        }
    }
    None
}

fn aggregate_case_metric_mode(
    cases: &serde_json::Map<String, Value>,
    keys: &[&str],
    strict: bool,
) -> Result<(Option<f64>, bool), String> {
    if cases.is_empty() {
        return Ok((None, false));
    }
    let mut case_count = 0usize;
    let mut present_count = 0usize;
    let mut invalid_entry = false;
    let mut sum = 0.0_f64;
    for case_val in cases.values() {
        case_count += 1;
        if !case_val.is_object() {
            invalid_entry = true;
            continue;
        }
        if let Some((field, raw)) = lookup_field(case_val, keys)
            && let Some(num) = parse_non_negative_f64_mode(raw, field, strict)?
        {
            sum += num;
            present_count += 1;
        }
    }
    if invalid_entry {
        return Ok((None, true));
    }
    if present_count == 0 || present_count != case_count {
        return Ok((None, false));
    }
    if !sum.is_finite() {
        return Err("Aggregated cost metric overflowed f64".to_string());
    }
    Ok((Some(sum), false))
}

pub fn extract_cost_metrics_with_cases_mode(
    traces: Option<&Value>,
    strict: bool,
) -> Result<ExtractedCostMetrics, String> {
    let Some(doc) = traces else {
        return Ok(ExtractedCostMetrics::default());
    };
    let mut total_tokens = None;
    let mut cost_usd = None;
    let sources = [doc.get("metrics"), Some(doc)];
    for source in sources.into_iter().flatten() {
        if !source.is_object() {
            continue;
        }
        if total_tokens.is_none()
            && let Some((field, val)) = lookup_field(source, &["totalTokens", "total_tokens"])
        {
            total_tokens = parse_non_negative_f64_mode(val, field, strict)?;
        }
        if cost_usd.is_none()
            && let Some((field, val)) = lookup_field(source, &["costUsd", "cost_usd"])
        {
            cost_usd = parse_non_negative_f64_mode(val, field, strict)?;
        }
    }
    let mut case_ids = None;
    let mut invalid_case_entry = false;
    if let Some(cases) = doc.get("cases").and_then(Value::as_object) {
        let ids: BTreeSet<String> = cases.keys().cloned().collect();
        if !ids.is_empty() {
            case_ids = Some(ids);
        }
        for case_val in cases.values() {
            if !case_val.is_object() {
                invalid_case_entry = true;
            }
        }
        if total_tokens.is_none() {
            let (tok, bad) = aggregate_case_metric_mode(
                cases,
                &["totalTokens", "total_tokens", "tokens"],
                strict,
            )?;
            total_tokens = tok;
            invalid_case_entry |= bad;
        }
        if cost_usd.is_none() {
            let (usd, bad) = aggregate_case_metric_mode(cases, &["costUsd", "cost_usd"], strict)?;
            cost_usd = usd;
            invalid_case_entry |= bad;
        }
    }
    Ok(ExtractedCostMetrics {
        metrics: EvalCostMetrics {
            total_tokens,
            cost_usd,
        },
        case_ids,
        invalid_case_entry,
    })
}

pub fn extract_cost_metrics_with_cases(
    traces: Option<&Value>,
) -> Result<ExtractedCostMetrics, String> {
    extract_cost_metrics_with_cases_mode(traces, true)
}

pub fn extract_cost_metrics(traces: Option<&Value>) -> Result<EvalCostMetrics, String> {
    extract_cost_metrics_with_cases(traces).map(|e| e.metrics)
}

fn check_single_ratio(baseline: Option<f64>, candidate: Option<f64>) -> (Option<f64>, bool, bool) {
    match (baseline, candidate) {
        (None, None) => (None, false, true),
        (Some(_), None) | (None, Some(_)) => (None, false, false),
        (Some(base), Some(cand)) => {
            if base == 0.0 {
                if cand == 0.0 {
                    (Some(0.0), false, true)
                } else {
                    (None, true, true)
                }
            } else {
                let ratio = cand / base;
                if ratio.is_finite() {
                    (Some(ratio), false, true)
                } else {
                    (None, true, true)
                }
            }
        }
    }
}

fn invalid_cost_parity_verdict(
    limit: f64,
    baseline: &EvalCostMetrics,
    candidate: &EvalCostMetrics,
) -> CostParityVerdict {
    CostParityVerdict {
        enforced: true,
        passed: false,
        reason: REASON_COST_PARITY_INVALID_INPUT,
        max_cost_ratio: limit,
        token_ratio: None,
        token_ratio_infinite: false,
        cost_usd_ratio: None,
        cost_usd_ratio_infinite: false,
        baseline_total_tokens: baseline.total_tokens,
        candidate_total_tokens: candidate.total_tokens,
        baseline_cost_usd: baseline.cost_usd,
        candidate_cost_usd: candidate.cost_usd,
    }
}

pub fn evaluate_cost_parity_with_cases(
    baseline: &ExtractedCostMetrics,
    candidate: &ExtractedCostMetrics,
    max_cost_ratio: Option<f64>,
    explicit_required: bool,
) -> Option<CostParityVerdict> {
    let limit = max_cost_ratio.unwrap_or(DEFAULT_MAX_COST_RATIO);
    if !limit.is_finite() || limit <= 0.0 {
        return Some(invalid_cost_parity_verdict(
            limit,
            &baseline.metrics,
            &candidate.metrics,
        ));
    }
    if baseline.metrics.has_invalid() || candidate.metrics.has_invalid() {
        return Some(invalid_cost_parity_verdict(
            limit,
            &baseline.metrics,
            &candidate.metrics,
        ));
    }
    if !(explicit_required || (baseline.has_any() && candidate.has_any())) {
        return None;
    }
    if baseline.invalid_case_entry || candidate.invalid_case_entry {
        return Some(CostParityVerdict {
            enforced: true,
            passed: false,
            reason: REASON_COST_PARITY_DATA_MISSING,
            max_cost_ratio: limit,
            token_ratio: None,
            token_ratio_infinite: false,
            cost_usd_ratio: None,
            cost_usd_ratio_infinite: false,
            baseline_total_tokens: baseline.metrics.total_tokens,
            candidate_total_tokens: candidate.metrics.total_tokens,
            baseline_cost_usd: baseline.metrics.cost_usd,
            candidate_cost_usd: candidate.metrics.cost_usd,
        });
    }
    let case_ids_mismatch = match (&baseline.case_ids, &candidate.case_ids) {
        (Some(base_ids), Some(cand_ids)) => base_ids != cand_ids,
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
    };
    if case_ids_mismatch {
        return Some(CostParityVerdict {
            enforced: true,
            passed: false,
            reason: REASON_COST_PARITY_DATA_MISSING,
            max_cost_ratio: limit,
            token_ratio: None,
            token_ratio_infinite: false,
            cost_usd_ratio: None,
            cost_usd_ratio_infinite: false,
            baseline_total_tokens: baseline.metrics.total_tokens,
            candidate_total_tokens: candidate.metrics.total_tokens,
            baseline_cost_usd: baseline.metrics.cost_usd,
            candidate_cost_usd: candidate.metrics.cost_usd,
        });
    }
    evaluate_cost_parity(
        &baseline.metrics,
        &candidate.metrics,
        max_cost_ratio,
        explicit_required,
    )
}

pub fn evaluate_cost_parity(
    baseline: &EvalCostMetrics,
    candidate: &EvalCostMetrics,
    max_cost_ratio: Option<f64>,
    explicit_required: bool,
) -> Option<CostParityVerdict> {
    let limit = max_cost_ratio.unwrap_or(DEFAULT_MAX_COST_RATIO);
    if !limit.is_finite() || limit <= 0.0 || baseline.has_invalid() || candidate.has_invalid() {
        return Some(invalid_cost_parity_verdict(limit, baseline, candidate));
    }
    if !(explicit_required || (baseline.has_any() && candidate.has_any())) {
        return None;
    }
    if !baseline.has_any() || !candidate.has_any() {
        return Some(CostParityVerdict {
            enforced: true,
            passed: false,
            reason: REASON_COST_PARITY_DATA_MISSING,
            max_cost_ratio: limit,
            token_ratio: None,
            token_ratio_infinite: false,
            cost_usd_ratio: None,
            cost_usd_ratio_infinite: false,
            baseline_total_tokens: baseline.total_tokens,
            candidate_total_tokens: candidate.total_tokens,
            baseline_cost_usd: baseline.cost_usd,
            candidate_cost_usd: candidate.cost_usd,
        });
    }

    let (token_ratio, token_ratio_infinite, token_pair_ok) =
        check_single_ratio(baseline.total_tokens, candidate.total_tokens);
    let (cost_usd_ratio, cost_usd_ratio_infinite, cost_pair_ok) =
        check_single_ratio(baseline.cost_usd, candidate.cost_usd);

    if !token_pair_ok || !cost_pair_ok {
        return Some(CostParityVerdict {
            enforced: true,
            passed: false,
            reason: REASON_COST_PARITY_DATA_MISSING,
            max_cost_ratio: limit,
            token_ratio,
            token_ratio_infinite,
            cost_usd_ratio,
            cost_usd_ratio_infinite,
            baseline_total_tokens: baseline.total_tokens,
            candidate_total_tokens: candidate.total_tokens,
            baseline_cost_usd: baseline.cost_usd,
            candidate_cost_usd: candidate.cost_usd,
        });
    }

    let token_exceeded = token_ratio_infinite || token_ratio.is_some_and(|r| r > limit + FLOAT_EPS);
    let cost_exceeded =
        cost_usd_ratio_infinite || cost_usd_ratio.is_some_and(|r| r > limit + FLOAT_EPS);
    let passed = !token_exceeded && !cost_exceeded;

    Some(CostParityVerdict {
        enforced: true,
        passed,
        reason: if passed {
            REASON_COST_PARITY_OK
        } else {
            REASON_COST_PARITY_EXCEEDED
        },
        max_cost_ratio: limit,
        token_ratio,
        token_ratio_infinite,
        cost_usd_ratio,
        cost_usd_ratio_infinite,
        baseline_total_tokens: baseline.total_tokens,
        candidate_total_tokens: candidate.total_tokens,
        baseline_cost_usd: baseline.cost_usd,
        candidate_cost_usd: candidate.cost_usd,
    })
}

pub fn invalid_cost_parity_public_verdict(
    max_cost_ratio: Option<f64>,
    baseline: &EvalCostMetrics,
    candidate: &EvalCostMetrics,
) -> CostParityVerdict {
    let limit = max_cost_ratio.unwrap_or(DEFAULT_MAX_COST_RATIO);
    invalid_cost_parity_verdict(limit, baseline, candidate)
}

pub fn invalid_noise_floor_public_verdict(
    score_delta: f64,
    min_delta: Option<f64>,
    multiplier: Option<f64>,
) -> NoiseFloorVerdict {
    invalid_noise_floor_verdict(
        score_delta,
        min_delta.unwrap_or(0.0),
        multiplier.unwrap_or(DEFAULT_NOISE_FLOOR_MULTIPLIER),
    )
}

pub fn extract_trial_scores_mode(traces: Option<&Value>, strict: bool) -> Result<Vec<f64>, String> {
    let Some(doc) = traces else {
        return Ok(Vec::new());
    };
    let raw = doc
        .get("metrics")
        .and_then(|m| m.get("trialScores").or_else(|| m.get("trial_scores")))
        .or_else(|| doc.get("trialScores").or_else(|| doc.get("trial_scores")));
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let Some(arr) = val.as_array() else {
        return if strict {
            Err("trialScores must be an array of finite numbers".to_string())
        } else {
            Ok(Vec::new())
        };
    };
    let mut scores = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(num) = item.as_f64() else {
            return if strict {
                Err("trialScores entries must be numeric".to_string())
            } else {
                Ok(Vec::new())
            };
        };
        if !num.is_finite() {
            return Err(format!("trialScores entry must be finite; got {num}"));
        }
        scores.push(num);
    }
    Ok(scores)
}

pub fn extract_trial_scores(traces: Option<&Value>) -> Result<Vec<f64>, String> {
    extract_trial_scores_mode(traces, true)
}

fn quantile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p * ((sorted.len() - 1) as f64);
    let lower = pos.floor() as usize;
    let upper = pos.ceil() as usize;
    if lower == upper {
        return sorted[lower];
    }
    let frac = pos - (lower as f64);
    sorted[lower] + frac * (sorted[upper] - sorted[lower])
}

pub fn compute_noise_floor_stats(scores: &[f64]) -> Option<NoiseFloorStats> {
    if scores.is_empty() || scores.iter().any(|s| !s.is_finite()) {
        return None;
    }
    let count = scores.len();
    let mean = scores.iter().sum::<f64>() / (count as f64);
    let stddev = if count >= 2 {
        let var = scores
            .iter()
            .map(|s| {
                let d = s - mean;
                d * d
            })
            .sum::<f64>()
            / ((count - 1) as f64);
        var.sqrt()
    } else {
        0.0
    };
    let mut sorted = scores.to_vec();
    sorted.sort_by(f64::total_cmp);
    let q1 = quantile_sorted(&sorted, 0.25);
    let q3 = quantile_sorted(&sorted, 0.75);
    let iqr = (q3 - q1).max(0.0);
    Some(NoiseFloorStats {
        count,
        mean,
        stddev,
        iqr,
    })
}

fn invalid_noise_floor_verdict(
    score_delta: f64,
    min_delta: f64,
    multiplier: f64,
) -> NoiseFloorVerdict {
    NoiseFloorVerdict {
        enforced: true,
        passed: false,
        reason: REASON_NOISE_FLOOR_INVALID_INPUT,
        score_delta,
        trial_mean_delta: None,
        required_delta: 0.0,
        min_delta,
        multiplier,
        baseline_noise: 0.0,
        baseline_stats: None,
        candidate_stats: None,
    }
}

pub fn evaluate_noise_floor(
    score_delta: f64,
    baseline_scores: &[f64],
    candidate_scores: &[f64],
    min_delta: Option<f64>,
    multiplier: Option<f64>,
) -> Option<NoiseFloorVerdict> {
    let mult = multiplier.unwrap_or(DEFAULT_NOISE_FLOOR_MULTIPLIER);
    let min_d = min_delta.unwrap_or(0.0);
    if !score_delta.is_finite()
        || !min_d.is_finite()
        || min_d < 0.0
        || !mult.is_finite()
        || mult < 0.0
        || baseline_scores.iter().any(|s| !s.is_finite())
        || candidate_scores.iter().any(|s| !s.is_finite())
    {
        return Some(invalid_noise_floor_verdict(score_delta, min_d, mult));
    }

    if min_delta.is_none() && multiplier.is_none() && baseline_scores.len() < 2 {
        return None;
    }

    let baseline_stats = compute_noise_floor_stats(baseline_scores);
    let candidate_stats = compute_noise_floor_stats(candidate_scores);

    if multiplier.is_some() && (baseline_scores.len() < 2 || candidate_scores.len() < 2) {
        return Some(NoiseFloorVerdict {
            enforced: true,
            passed: false,
            reason: REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS,
            score_delta,
            trial_mean_delta: None,
            required_delta: min_d,
            min_delta: min_d,
            multiplier: mult,
            baseline_noise: baseline_stats.as_ref().map_or(0.0, |s| s.stddev),
            baseline_stats,
            candidate_stats,
        });
    }

    let baseline_noise = if baseline_scores.len() >= 2 {
        baseline_stats.as_ref().map_or(0.0, |s| s.stddev)
    } else {
        0.0
    };
    let scaled_noise = mult * baseline_noise;
    if !scaled_noise.is_finite() {
        return Some(invalid_noise_floor_verdict(score_delta, min_d, mult));
    }
    let required_delta = min_d.max(scaled_noise);
    let trial_mean_delta = match (&baseline_stats, &candidate_stats) {
        (Some(b), Some(c)) => Some(c.mean - b.mean),
        _ => None,
    };
    let static_ok = score_delta + FLOAT_EPS >= required_delta;
    let trials_ok = trial_mean_delta.is_none_or(|d| d + FLOAT_EPS >= required_delta);
    let passed = static_ok && trials_ok;

    Some(NoiseFloorVerdict {
        enforced: true,
        passed,
        reason: if passed {
            REASON_NOISE_FLOOR_OK
        } else {
            REASON_BELOW_NOISE_FLOOR
        },
        score_delta,
        trial_mean_delta,
        required_delta,
        min_delta: min_d,
        multiplier: mult,
        baseline_noise,
        baseline_stats,
        candidate_stats,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeOutcome {
    pub case_id: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegradeConsistencyVerdict {
    pub enforced: bool,
    pub passed: bool,
    pub reason: &'static str,
    pub total_cases: usize,
    pub agreed_cases: usize,
    pub disagreed_cases: usize,
    pub consistency_rate: f64,
    pub disagreed_case_ids: Vec<String>,
}

impl RegradeConsistencyVerdict {
    pub fn to_json(&self) -> Value {
        json!({
            "enforced": self.enforced,
            "passed": self.passed,
            "reason": self.reason,
            "totalCases": self.total_cases,
            "agreedCases": self.agreed_cases,
            "disagreedCases": self.disagreed_cases,
            "consistencyRate": round_decimals(self.consistency_rate, 6),
            "disagreedCaseIds": self.disagreed_case_ids,
        })
    }
}

fn index_grade_outcomes(outcomes: &[GradeOutcome]) -> (BTreeMap<&str, bool>, BTreeSet<&str>) {
    let mut map: BTreeMap<&str, bool> = BTreeMap::new();
    let mut conflicts: BTreeSet<&str> = BTreeSet::new();
    for entry in outcomes {
        let key = entry.case_id.as_str();
        if let Some(&prev) = map.get(key) {
            if prev != entry.passed {
                conflicts.insert(key);
            }
        } else {
            map.insert(key, entry.passed);
        }
    }
    (map, conflicts)
}

pub fn evaluate_regrade_consistency(
    first_pass: &[GradeOutcome],
    second_pass: &[GradeOutcome],
) -> RegradeConsistencyVerdict {
    let (first_map, first_conflicts) = index_grade_outcomes(first_pass);
    let (second_map, second_conflicts) = index_grade_outcomes(second_pass);
    let mut all_ids: BTreeSet<&str> = BTreeSet::new();
    all_ids.extend(first_map.keys().copied());
    all_ids.extend(second_map.keys().copied());
    if all_ids.is_empty() {
        return RegradeConsistencyVerdict {
            enforced: true,
            passed: false,
            reason: REASON_GRADER_EMPTY,
            total_cases: 0,
            agreed_cases: 0,
            disagreed_cases: 0,
            consistency_rate: 0.0,
            disagreed_case_ids: Vec::new(),
        };
    }
    let mut agreed_cases = 0usize;
    let mut disagreed_case_ids = Vec::new();
    for case_id in &all_ids {
        let has_conflict = first_conflicts.contains(case_id) || second_conflicts.contains(case_id);
        let agreed = !has_conflict
            && match (first_map.get(case_id), second_map.get(case_id)) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            };
        if agreed {
            agreed_cases += 1;
        } else {
            disagreed_case_ids.push((*case_id).to_string());
        }
    }
    let total_cases = all_ids.len();
    let disagreed_cases = disagreed_case_ids.len();
    let consistency_rate = agreed_cases as f64 / total_cases as f64;
    let passed = disagreed_cases == 0;
    RegradeConsistencyVerdict {
        enforced: true,
        passed,
        reason: if passed {
            REASON_GRADER_CONSISTENT
        } else {
            REASON_GRADER_INCONSISTENT
        },
        total_cases,
        agreed_cases,
        disagreed_cases,
        consistency_rate,
        disagreed_case_ids,
    }
}

pub fn regrade_not_provided_verdict() -> RegradeConsistencyVerdict {
    RegradeConsistencyVerdict {
        enforced: false,
        passed: false,
        reason: REASON_REGRADE_NOT_PROVIDED,
        total_cases: 0,
        agreed_cases: 0,
        disagreed_cases: 0,
        consistency_rate: 0.0,
        disagreed_case_ids: Vec::new(),
    }
}

pub fn run_regrade_check<T, G>(items: &[T], mut grader: G) -> RegradeConsistencyVerdict
where
    G: FnMut(usize, &T) -> GradeOutcome,
{
    let first_pass: Vec<GradeOutcome> = items.iter().map(|item| grader(0, item)).collect();
    let second_pass: Vec<GradeOutcome> = items.iter().map(|item| grader(1, item)).collect();
    evaluate_regrade_consistency(&first_pass, &second_pass)
}

pub fn run_regrade_check_outcomes<G>(mut grader: G) -> RegradeConsistencyVerdict
where
    G: FnMut(usize) -> Vec<GradeOutcome>,
{
    let first_pass = grader(0);
    let second_pass = grader(1);
    evaluate_regrade_consistency(&first_pass, &second_pass)
}

pub fn load_regrade_outcomes_from_dir(
    regrade_dir: &Path,
    file_name: &str,
    skill_path: &Path,
    benchmark_doc: &Value,
) -> Result<Vec<GradeOutcome>, String> {
    let path = regrade_dir.join(file_name);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let doc = load_json_object(&path)?;
    if let Some(raw_grades) = doc.get("grades") {
        let Some(arr) = raw_grades.as_array() else {
            return Err(format!(
                "Invalid 'grades' array in regrade file {}",
                path.display()
            ));
        };
        let mut outcomes = Vec::with_capacity(arr.len());
        for entry in arr {
            let Some(case_id) = entry.get("caseId").and_then(Value::as_str) else {
                return Err(format!(
                    "Missing string 'caseId' in regrade file {}",
                    path.display()
                ));
            };
            let Some(passed) = entry.get("passed").and_then(Value::as_bool) else {
                return Err(format!(
                    "Missing boolean 'passed' in regrade file {}",
                    path.display()
                ));
            };
            outcomes.push(GradeOutcome {
                case_id: case_id.to_string(),
                passed,
            });
        }
        return Ok(outcomes);
    }
    let unsealed_trace_case_ids: Vec<&str> = benchmark_doc
        .get("cases")
        .and_then(Value::as_array)
        .map(|cases| {
            cases
                .iter()
                .filter(|case| {
                    case.get("kind").and_then(Value::as_str) == Some("trace_replay")
                        && !case.get("trace").is_some_and(Value::is_object)
                })
                .filter_map(|case| case.get("id").and_then(Value::as_str))
                .filter(|id| !id.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    if unsealed_trace_case_ids.is_empty() {
        return Ok(Vec::new());
    }
    let trace_map = extract_trace_cases_map(&doc);
    if !unsealed_trace_case_ids
        .iter()
        .all(|cid| trace_map.get(*cid).is_some_and(Value::is_object))
    {
        return Ok(Vec::new());
    }
    let outcome = evaluate_skill_bundle(skill_path, Some(benchmark_doc), Some(&doc))?;
    Ok(extract_grade_outcomes_from_report(&outcome.report))
}

pub fn extract_grade_outcomes_from_report(report: &Value) -> Vec<GradeOutcome> {
    let Some(checks) = report.get("checks").and_then(Value::as_array) else {
        return Vec::new();
    };
    checks
        .iter()
        .map(|entry| {
            let case_id = entry.get("caseId").and_then(Value::as_str).unwrap_or("");
            let check_id = entry.get("checkId").and_then(Value::as_str).unwrap_or("");
            let passed = entry
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            GradeOutcome {
                case_id: format!("{case_id}::{check_id}"),
                passed,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeBucket {
    ModelQuality,
    InfraNoise,
}

impl OutcomeBucket {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModelQuality => BUCKET_MODEL_QUALITY,
            Self::InfraNoise => BUCKET_INFRA_NOISE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutcomeClassification {
    pub case_id: String,
    pub status: String,
    pub bucket: OutcomeBucket,
    pub is_infra_noise: bool,
}

impl OutcomeClassification {
    pub fn to_json(&self) -> Value {
        json!({
            "caseId": self.case_id,
            "status": self.status,
            "bucket": self.bucket.as_str(),
            "isInfraNoise": self.is_infra_noise,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InfraNoiseSummary {
    pub total_outcomes: usize,
    pub infra_noise_count: usize,
    pub model_quality_count: usize,
    pub timeout_count: usize,
    pub truncated_count: usize,
    pub infra_noise_rate: f64,
    pub classifications: Vec<OutcomeClassification>,
    pub infra_noise_case_ids: Vec<String>,
}

impl InfraNoiseSummary {
    pub fn to_json(&self) -> Value {
        json!({
            "totalOutcomes": self.total_outcomes,
            "infraNoiseCount": self.infra_noise_count,
            "modelQualityCount": self.model_quality_count,
            "timeoutCount": self.timeout_count,
            "truncatedCount": self.truncated_count,
            "infraNoiseRate": round_decimals(self.infra_noise_rate, 6),
            "infraNoiseCaseIds": self.infra_noise_case_ids,
            "classifications": self.classifications.iter().map(OutcomeClassification::to_json).collect::<Vec<_>>(),
        })
    }
}

fn is_timeout_status(normalized: &str) -> bool {
    matches!(
        normalized,
        "timeout" | "timed_out" | "timeout_error" | "deadline_exceeded"
    )
}

fn is_truncated_status(normalized: &str) -> bool {
    matches!(
        normalized,
        "truncated"
            | "output_truncated"
            | "context_truncated"
            | "length_truncated"
            | "max_tokens"
            | "length"
    )
}

pub fn is_infra_noise_status(status: &str) -> bool {
    let normalized = status.trim().to_ascii_lowercase();
    is_timeout_status(&normalized)
        || is_truncated_status(&normalized)
        || normalized == BUCKET_INFRA_NOISE
}

pub fn classify_outcome_status(case_id: &str, status: &str) -> OutcomeClassification {
    let normalized = status.trim().to_ascii_lowercase();
    let is_infra_noise = is_infra_noise_status(&normalized);
    OutcomeClassification {
        case_id: case_id.to_string(),
        status: normalized,
        bucket: if is_infra_noise {
            OutcomeBucket::InfraNoise
        } else {
            OutcomeBucket::ModelQuality
        },
        is_infra_noise,
    }
}

fn detect_case_status(case_obj: &Value) -> Option<String> {
    let bool_true = |key: &str| case_obj.get(key).and_then(Value::as_bool).unwrap_or(false);
    if bool_true("timedOut") || bool_true("timed_out") || bool_true("timeout") {
        return Some("timeout".to_string());
    }
    if bool_true("truncated") {
        return Some("truncated".to_string());
    }
    let mut fallback: Option<String> = None;
    for key in [
        "status",
        "outcome",
        "finishReason",
        "finish_reason",
        "stopReason",
        "stop_reason",
    ] {
        if let Some(raw) = case_obj.get(key).and_then(Value::as_str) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let normalized = trimmed.to_ascii_lowercase();
                if is_infra_noise_status(&normalized) {
                    return Some(normalized);
                }
                if fallback.is_none() {
                    fallback = Some(normalized);
                }
            }
        }
    }
    fallback
}

fn summarize_outcome_classifications(
    classifications: Vec<OutcomeClassification>,
) -> InfraNoiseSummary {
    let mut timeout_count = 0usize;
    let mut truncated_count = 0usize;
    let mut infra_noise_case_set = BTreeSet::new();
    let mut infra_noise_count = 0usize;
    for item in &classifications {
        if is_timeout_status(&item.status) {
            timeout_count += 1;
        } else if is_truncated_status(&item.status) {
            truncated_count += 1;
        }
        if item.is_infra_noise {
            infra_noise_count += 1;
            infra_noise_case_set.insert(item.case_id.clone());
        }
    }
    let total_outcomes = classifications.len();
    let model_quality_count = total_outcomes.saturating_sub(infra_noise_count);
    let infra_noise_rate = if total_outcomes > 0 {
        infra_noise_count as f64 / total_outcomes as f64
    } else {
        0.0
    };
    InfraNoiseSummary {
        total_outcomes,
        infra_noise_count,
        model_quality_count,
        timeout_count,
        truncated_count,
        infra_noise_rate,
        classifications,
        infra_noise_case_ids: infra_noise_case_set.into_iter().collect(),
    }
}

pub fn classify_trace_outcomes(traces: Option<&Value>) -> InfraNoiseSummary {
    let mut classifications = Vec::new();
    if let Some(doc) = traces {
        let cases_map = extract_trace_cases_map(doc);
        for (case_id, case_val) in &cases_map {
            if let Some(status) = detect_case_status(case_val) {
                classifications.push(classify_outcome_status(case_id, &status));
            }
        }
        if let Some(outcomes) = doc.get("outcomes").and_then(Value::as_array) {
            for (idx, item) in outcomes.iter().enumerate() {
                let fallback_id = format!("outcome-{idx}");
                let case_id = item
                    .get("caseId")
                    .or_else(|| item.get("case_id"))
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or(&fallback_id);
                if let Some(status) = detect_case_status(item) {
                    classifications.push(classify_outcome_status(case_id, &status));
                }
            }
        }
    }
    summarize_outcome_classifications(classifications)
}

pub fn classify_effective_eval_outcomes(
    benchmark_doc: Option<&Value>,
    traces: Option<&Value>,
) -> InfraNoiseSummary {
    let mut classifications = classify_trace_outcomes(traces).classifications;
    if let Some(cases) = benchmark_doc
        .and_then(|doc| doc.get("cases"))
        .and_then(Value::as_array)
    {
        for case in cases {
            if case.get("kind").and_then(Value::as_str) != Some("trace_replay") {
                continue;
            }
            let Some(case_id) = case.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(sealed_trace) = case.get("trace").filter(|v| v.is_object()) else {
                continue;
            };
            classifications.retain(|c| c.case_id != case_id);
            if let Some(status) = detect_case_status(sealed_trace) {
                classifications.push(classify_outcome_status(case_id, &status));
            }
        }
    }
    summarize_outcome_classifications(classifications)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaturationVerdict {
    pub valid: bool,
    pub saturated: bool,
    pub pass_rate: f64,
    pub threshold: f64,
    pub warning: Option<&'static str>,
    pub recommendation: Option<&'static str>,
}

impl SaturationVerdict {
    pub fn to_json(&self) -> Value {
        json!({
            "valid": self.valid,
            "saturated": self.saturated,
            "passRate": (self.pass_rate.is_finite() && (0.0..=1.0).contains(&self.pass_rate)).then(|| round_decimals(self.pass_rate, 6)),
            "threshold": (self.threshold.is_finite() && (0.0..=1.0).contains(&self.threshold)).then(|| round_decimals(self.threshold, 6)),
            "warning": self.warning,
            "recommendation": self.recommendation,
        })
    }
}

pub fn compute_benchmark_case_pass_rate(report: &Value) -> Option<f64> {
    let checks = report.get("checks").and_then(Value::as_array)?;
    let mut case_results: BTreeMap<&str, bool> = BTreeMap::new();
    for entry in checks {
        let Some(case_id) = entry.get("caseId").and_then(Value::as_str) else {
            continue;
        };
        if case_id.is_empty() {
            continue;
        }
        let is_case = match entry.get("checkKind").and_then(Value::as_str) {
            Some("case") => true,
            Some(_) => false,
            None => case_id != "layer0.static" && case_id != "benchmark.schema",
        };
        if !is_case {
            continue;
        }
        let passed = entry
            .get("passed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let slot = case_results.entry(case_id).or_insert(true);
        *slot &= passed;
    }
    if case_results.is_empty() {
        return None;
    }
    let passed_cases = case_results.values().filter(|&&ok| ok).count();
    Some(passed_cases as f64 / case_results.len() as f64)
}

pub fn evaluate_saturation(pass_rate: f64, threshold: Option<f64>) -> SaturationVerdict {
    let thresh = threshold.unwrap_or(SATURATION_PASS_RATE_THRESHOLD);
    let valid = pass_rate.is_finite()
        && (0.0..=1.0).contains(&pass_rate)
        && thresh.is_finite()
        && (0.0..=1.0).contains(&thresh);
    let saturated = valid && pass_rate >= thresh;
    SaturationVerdict {
        valid,
        saturated,
        pass_rate,
        threshold: thresh,
        warning: saturated.then_some(WARNING_SATURATED_SHIFT_TO_COST_LATENCY),
        recommendation: saturated.then_some(RECOMMENDATION_SHIFT_TO_COST_LATENCY),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverfitVerdict {
    pub enforced: bool,
    pub overfit: bool,
    pub should_revert: bool,
    pub verdict: &'static str,
    pub reason: &'static str,
    pub train_baseline_score: f64,
    pub train_candidate_score: f64,
    pub train_delta: f64,
    pub holdout_baseline_score: f64,
    pub holdout_candidate_score: f64,
    pub holdout_delta: f64,
}

impl OverfitVerdict {
    pub fn to_json(&self) -> Value {
        json!({
            "enforced": self.enforced,
            "overfit": self.overfit,
            "shouldRevert": self.should_revert,
            "verdict": self.verdict,
            "reason": self.reason,
            "trainBaselineScore": self.train_baseline_score.is_finite().then(|| round_decimals(self.train_baseline_score, 6)),
            "trainCandidateScore": self.train_candidate_score.is_finite().then(|| round_decimals(self.train_candidate_score, 6)),
            "trainDelta": self.train_delta.is_finite().then(|| round_decimals(self.train_delta, 6)),
            "holdoutBaselineScore": self.holdout_baseline_score.is_finite().then(|| round_decimals(self.holdout_baseline_score, 6)),
            "holdoutCandidateScore": self.holdout_candidate_score.is_finite().then(|| round_decimals(self.holdout_candidate_score, 6)),
            "holdoutDelta": self.holdout_delta.is_finite().then(|| round_decimals(self.holdout_delta, 6)),
        })
    }
}

pub fn evaluate_overfit(
    train_baseline_score: f64,
    train_candidate_score: f64,
    holdout_baseline_score: f64,
    holdout_candidate_score: f64,
) -> OverfitVerdict {
    let in_unit_range = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
    if !in_unit_range(train_baseline_score)
        || !in_unit_range(train_candidate_score)
        || !in_unit_range(holdout_baseline_score)
        || !in_unit_range(holdout_candidate_score)
    {
        return OverfitVerdict {
            enforced: true,
            overfit: false,
            should_revert: true,
            verdict: VERDICT_REVERTED_OVERFIT,
            reason: REASON_OVERFIT_INVALID_INPUT,
            train_baseline_score,
            train_candidate_score,
            train_delta: f64::NAN,
            holdout_baseline_score,
            holdout_candidate_score,
            holdout_delta: f64::NAN,
        };
    }
    let train_delta = train_candidate_score - train_baseline_score;
    let holdout_delta = holdout_candidate_score - holdout_baseline_score;
    let holdout_perfect_maintained =
        holdout_baseline_score >= 1.0 - FLOAT_EPS && holdout_candidate_score >= 1.0 - FLOAT_EPS;
    let overfit =
        train_delta > FLOAT_EPS && holdout_delta <= FLOAT_EPS && !holdout_perfect_maintained;
    OverfitVerdict {
        enforced: true,
        overfit,
        should_revert: overfit,
        verdict: if overfit {
            VERDICT_REVERTED_OVERFIT
        } else {
            VERDICT_PASS
        },
        reason: if overfit {
            REASON_OVERFIT_REVERTED
        } else {
            REASON_OVERFIT_NONE
        },
        train_baseline_score,
        train_candidate_score,
        train_delta,
        holdout_baseline_score,
        holdout_candidate_score,
        holdout_delta,
    }
}

#[derive(Debug, Clone, Default)]
pub struct StallSignals {
    pub consecutive_stalls: usize,
    pub has_infra_noise: bool,
    pub saturated: bool,
    pub grader_inconsistent: bool,
    pub stale_model_prior_detected: bool,
    pub non_edit_stall_threshold: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StallDiagnosis {
    pub stalled: bool,
    pub consecutive_stalls: usize,
    pub root_causes: Vec<&'static str>,
    pub primary_root_cause: &'static str,
    pub summary: String,
}

impl StallDiagnosis {
    pub fn to_json(&self) -> Value {
        json!({
            "stalled": self.stalled,
            "consecutiveStalls": self.consecutive_stalls,
            "rootCauses": self.root_causes,
            "primaryRootCause": self.primary_root_cause,
            "summary": self.summary,
        })
    }
}

pub fn extract_stale_model_prior_flag(traces: Option<&Value>) -> bool {
    let Some(doc) = traces else {
        return false;
    };
    let flag_in = |obj: &Value| {
        obj.get("staleModelPrior")
            .or_else(|| obj.get("stale_model_prior"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    doc.get("metrics").is_some_and(flag_in) || flag_in(doc)
}

pub fn classify_stall_root_causes(signals: &StallSignals) -> StallDiagnosis {
    let threshold = if signals.non_edit_stall_threshold == 0 {
        DEFAULT_STALL_THRESHOLD
    } else {
        signals.non_edit_stall_threshold
    };
    if signals.consecutive_stalls < threshold {
        return StallDiagnosis {
            stalled: false,
            consecutive_stalls: signals.consecutive_stalls,
            root_causes: Vec::new(),
            primary_root_cause: "none",
            summary: "not_stalled".to_string(),
        };
    }
    let mut root_causes = Vec::new();
    if signals.grader_inconsistent {
        root_causes.push(STALL_ROOT_CAUSE_GRADER_INCONSISTENT);
    }
    if signals.has_infra_noise {
        root_causes.push(STALL_ROOT_CAUSE_INFRA_NOISE);
    }
    if signals.saturated {
        root_causes.push(STALL_ROOT_CAUSE_SATURATION);
    }
    if signals.stale_model_prior_detected {
        root_causes.push(STALL_ROOT_CAUSE_STALE_MODEL_PRIOR);
    }
    if root_causes.is_empty() {
        root_causes.push(STALL_ROOT_CAUSE_UNEXPLAINED);
    }
    let primary_root_cause = root_causes[0];
    let summary = format!(
        "stalled_after_{}_rounds:{}",
        signals.consecutive_stalls,
        root_causes.join(",")
    );
    StallDiagnosis {
        stalled: true,
        consecutive_stalls: signals.consecutive_stalls,
        root_causes,
        primary_root_cause,
        summary,
    }
}
