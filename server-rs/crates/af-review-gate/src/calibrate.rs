use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::attribute::{AttributeOptions, AttributeReport, attribute_repo};
use crate::breaker::BPS_SCALE;

pub const CALIBRATE_SCHEMA: &str = "af-review-gate.calibrate.v1";
pub const UNSHIP_TRIGGER: &str = "Remove Class B read-only calibrate subcommand once af-core natively records run-level outcome calibration (#691)";
pub const RELAXATION_HOLD_REASON: &str = "Review floor relaxation requires CONTRACTS §15.2 amendment, formal model counterexample-0 proof, and explicit owner approval (#691)";
pub const DEFAULT_CALIBRATE_MIN_SAMPLES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationVerdict {
    Inconclusive,
    Calibrated,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StratifiedBreakerStatus {
    InsufficientSamples,
    BaselineUnconfigured,
    Healthy,
    Breached,
    InvalidCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StratifiedBreakerAssessment {
    pub stratum: String,
    pub samples: usize,
    pub fixes: usize,
    pub observed_bps: Option<u32>,
    pub baseline_bps: Option<u32>,
    pub max_delta_bps: Option<u32>,
    pub threshold_bps: Option<u32>,
    pub min_samples: usize,
    pub status: StratifiedBreakerStatus,
    pub tightens_qualification_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationReport {
    pub schema: String,
    pub head_sha: String,
    pub verdict: CalibrationVerdict,
    pub disabled: bool,
    pub window_days: u64,
    pub null_window_days: u64,
    pub min_samples: usize,
    pub observed_logic_commits: usize,
    pub relaxation_recommended: bool,
    pub relaxation_hold_reason: String,
    pub small_stratum_breaker: StratifiedBreakerAssessment,
    pub large_stratum_breaker: StratifiedBreakerAssessment,
    pub small_null_window_observed_rate: f64,
    pub small_null_window_expected_rate: f64,
    pub large_null_window_observed_rate: f64,
    pub large_null_window_expected_rate: f64,
    pub skipped_errors_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalibrateOptions {
    pub attribute: AttributeOptions,
    pub min_samples: usize,
    pub small_baseline_bps: Option<u32>,
    pub large_baseline_bps: Option<u32>,
    pub max_delta_bps: Option<u32>,
}

impl Default for CalibrateOptions {
    fn default() -> Self {
        Self {
            attribute: AttributeOptions::default(),
            min_samples: DEFAULT_CALIBRATE_MIN_SAMPLES,
            small_baseline_bps: None,
            large_baseline_bps: None,
            max_delta_bps: None,
        }
    }
}

pub fn evaluate_stratified_followup_b3(
    stratum: &str,
    samples: usize,
    fixes: usize,
    baseline_bps: Option<u32>,
    max_delta_bps: Option<u32>,
    min_samples: usize,
) -> StratifiedBreakerAssessment {
    let min_req = min_samples.max(1);
    if fixes > samples {
        return StratifiedBreakerAssessment {
            stratum: stratum.to_string(),
            samples,
            fixes,
            observed_bps: None,
            baseline_bps,
            max_delta_bps,
            threshold_bps: None,
            min_samples: min_req,
            status: StratifiedBreakerStatus::InvalidCounts,
            tightens_qualification_only: true,
        };
    }

    let observed_bps = if samples == 0 {
        Some(0)
    } else {
        let num = (fixes as u128).saturating_mul(u128::from(BPS_SCALE));
        Some(u32::try_from(num / (samples as u128)).unwrap_or(BPS_SCALE))
    };

    let threshold_bps = match (baseline_bps, max_delta_bps) {
        (Some(base), Some(delta)) => Some(base.saturating_add(delta).min(BPS_SCALE)),
        _ => None,
    };

    let status = if samples < min_req {
        StratifiedBreakerStatus::InsufficientSamples
    } else if let Some(threshold) = threshold_bps {
        let lhs = (fixes as u128).saturating_mul(u128::from(BPS_SCALE));
        let rhs = (samples as u128).saturating_mul(u128::from(threshold));
        if lhs > rhs {
            StratifiedBreakerStatus::Breached
        } else {
            StratifiedBreakerStatus::Healthy
        }
    } else {
        StratifiedBreakerStatus::BaselineUnconfigured
    };

    StratifiedBreakerAssessment {
        stratum: stratum.to_string(),
        samples,
        fixes,
        observed_bps,
        baseline_bps,
        max_delta_bps,
        threshold_bps,
        min_samples: min_req,
        status,
        tightens_qualification_only: true,
    }
}

pub fn calibrate_from_attribute_report(
    report: &AttributeReport,
    opts: &CalibrateOptions,
) -> CalibrationReport {
    let min_samples = opts.min_samples.max(1);
    if report.disabled {
        return CalibrationReport {
            schema: CALIBRATE_SCHEMA.to_string(),
            head_sha: report.head_sha.clone(),
            verdict: CalibrationVerdict::Disabled,
            disabled: true,
            window_days: report.window_days,
            null_window_days: report.null_window_days,
            min_samples,
            observed_logic_commits: 0,
            relaxation_recommended: false,
            relaxation_hold_reason: RELAXATION_HOLD_REASON.to_string(),
            small_stratum_breaker: evaluate_stratified_followup_b3(
                "small",
                0,
                0,
                opts.small_baseline_bps,
                opts.max_delta_bps,
                min_samples,
            ),
            large_stratum_breaker: evaluate_stratified_followup_b3(
                "large",
                0,
                0,
                opts.large_baseline_bps,
                opts.max_delta_bps,
                min_samples,
            ),
            small_null_window_observed_rate: 0.0,
            small_null_window_expected_rate: 0.0,
            large_null_window_observed_rate: 0.0,
            large_null_window_expected_rate: 0.0,
            skipped_errors_count: 0,
        };
    }

    let small_breaker = evaluate_stratified_followup_b3(
        "small",
        report.summary.small_stratum.total_logic_commits,
        report.summary.small_stratum.upper_bound_attributed_commits,
        opts.small_baseline_bps,
        opts.max_delta_bps,
        min_samples,
    );
    let large_breaker = evaluate_stratified_followup_b3(
        "large",
        report.summary.large_stratum.total_logic_commits,
        report.summary.large_stratum.upper_bound_attributed_commits,
        opts.large_baseline_bps,
        opts.max_delta_bps,
        min_samples,
    );

    let strata_valid = small_breaker.status != StratifiedBreakerStatus::InvalidCounts
        && large_breaker.status != StratifiedBreakerStatus::InvalidCounts;
    let strata_sufficient = report.summary.small_stratum.total_logic_commits >= min_samples
        && report.summary.large_stratum.total_logic_commits >= min_samples;

    let verdict = if report.skipped_errors.is_empty() && strata_valid && strata_sufficient {
        CalibrationVerdict::Calibrated
    } else {
        CalibrationVerdict::Inconclusive
    };

    CalibrationReport {
        schema: CALIBRATE_SCHEMA.to_string(),
        head_sha: report.head_sha.clone(),
        verdict,
        disabled: false,
        window_days: report.window_days,
        null_window_days: report.null_window_days,
        min_samples,
        observed_logic_commits: report.summary.logic_commits,
        relaxation_recommended: false,
        relaxation_hold_reason: RELAXATION_HOLD_REASON.to_string(),
        small_stratum_breaker: small_breaker,
        large_stratum_breaker: large_breaker,
        small_null_window_observed_rate: report.summary.small_stratum.upper_bound_null_window_rate,
        small_null_window_expected_rate: report.summary.small_stratum.null_expected_rate,
        large_null_window_observed_rate: report.summary.large_stratum.upper_bound_null_window_rate,
        large_null_window_expected_rate: report.summary.large_stratum.null_expected_rate,
        skipped_errors_count: report.skipped_errors.len(),
    }
}

pub fn calibrate_repo(
    repo_root: &Path,
    opts: &CalibrateOptions,
) -> Result<CalibrationReport, String> {
    let attr = attribute_repo(repo_root, &opts.attribute)?;
    Ok(calibrate_from_attribute_report(&attr, opts))
}
