use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::eval_golden::round_decimals;

use super::constants::{
    DEFAULT_MAX_COST_RATIO, DEFAULT_NOISE_FLOOR_MULTIPLIER, REASON_BELOW_NOISE_FLOOR,
    REASON_COST_PARITY_DATA_MISSING, REASON_COST_PARITY_EXCEEDED, REASON_COST_PARITY_INVALID_INPUT,
    REASON_COST_PARITY_OK, REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS,
    REASON_NOISE_FLOOR_INVALID_INPUT, REASON_NOISE_FLOOR_OK,
};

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
