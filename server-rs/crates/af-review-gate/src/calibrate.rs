use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::attribute::{
    AttributeOptions, AttributeReport, SMALL_COMMIT_LOC_THRESHOLD, attribute_repo,
};
use crate::breaker::BPS_SCALE;
use crate::eligibility::{EligibilityReport, MergeEligibility};
use crate::policy::GateMode;
use crate::tier::RiskTier;

pub const CALIBRATE_SCHEMA: &str = "af-review-gate.calibrate.v1";
pub const SHADOW_OBSERVATION_SCHEMA: &str = "af-review-gate.shadow-observation.v1";
pub const UNSHIP_TRIGGER: &str = "Remove Class B shadow-observation, stratified B-3 calibration, and calibrate subcommand once af-core natively records run-level outcome calibration and provider-independence proofs (#691)";
pub const RELAXATION_HOLD_REASON: &str = "Review floor relaxation requires CONTRACTS §15.2 amendment, formal model counterexample-0 proof, and explicit owner approval (#691)";
pub const DEFAULT_CALIBRATE_MIN_SAMPLES: usize = 100;
pub const DEFAULT_SMALL_STRATUM_BASELINE_BPS: u32 = 2_400;
pub const DEFAULT_LARGE_STRATUM_BASELINE_BPS: u32 = 4_600;
pub const DEFAULT_STRATUM_MAX_DELTA_BPS: u32 = 1_000;
pub const DEFAULT_STRATUM_MIN_SAMPLES: usize = 100;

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
    Healthy,
    Breached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StratifiedBreakerAssessment {
    pub stratum: String,
    pub samples: usize,
    pub fixes: usize,
    pub observed_bps: u32,
    pub baseline_bps: u32,
    pub max_delta_bps: u32,
    pub threshold_bps: u32,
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
    pub min_samples: usize,
    pub observed_logic_commits: usize,
    pub relaxation_recommended: bool,
    pub relaxation_hold_reason: String,
    pub small_stratum_breaker: StratifiedBreakerAssessment,
    pub large_stratum_breaker: StratifiedBreakerAssessment,
    pub small_observed_rate: f64,
    pub small_null_rate: f64,
    pub large_observed_rate: f64,
    pub large_null_rate: f64,
    pub skipped_errors_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalibrateOptions {
    pub attribute: AttributeOptions,
    pub min_samples: usize,
    pub small_baseline_bps: u32,
    pub large_baseline_bps: u32,
    pub max_delta_bps: u32,
}

impl Default for CalibrateOptions {
    fn default() -> Self {
        Self {
            attribute: AttributeOptions::default(),
            min_samples: DEFAULT_CALIBRATE_MIN_SAMPLES,
            small_baseline_bps: DEFAULT_SMALL_STRATUM_BASELINE_BPS,
            large_baseline_bps: DEFAULT_LARGE_STRATUM_BASELINE_BPS,
            max_delta_bps: DEFAULT_STRATUM_MAX_DELTA_BPS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowObservation {
    pub schema: String,
    pub head_sha: String,
    pub gate_mode: GateMode,
    pub effective_action: String,
    pub tier: RiskTier,
    pub computed_eligibility: MergeEligibility,
    pub loc_added: u64,
    pub size_stratum: String,
    pub reviewer_providers: Vec<String>,
    pub distinct_provider_families: Vec<String>,
    pub provider_independence_ok: bool,
    pub relaxation_applied: bool,
}

pub fn normalize_provider_family(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    if lower.contains("claude")
        || lower.contains("opus")
        || lower.contains("sonnet")
        || lower.contains("haiku")
        || lower.contains("fable")
        || lower.contains("anthropic")
    {
        return "claude".to_string();
    }
    if lower.contains("gemini")
        || lower.contains("neon")
        || lower.contains("agy")
        || lower.contains("antigravity")
        || lower.contains("google")
    {
        return "gemini".to_string();
    }
    if lower.contains("codex")
        || lower.contains("gpt")
        || lower.contains("openai")
        || lower.contains("o1")
        || lower.contains("o3")
        || lower.contains("o4")
        || lower.contains("astra")
    {
        return "codex".to_string();
    }
    lower
        .split([':', '/', '@', '-', '_'])
        .next()
        .unwrap_or(&lower)
        .to_string()
}

pub fn distinct_provider_families(reviewers: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for raw in reviewers {
        let fam = normalize_provider_family(raw);
        if !fam.is_empty() {
            set.insert(fam);
        }
    }
    set.into_iter().collect()
}

pub fn build_shadow_observation(
    gate_mode: GateMode,
    eligibility: &EligibilityReport,
    loc_added: u64,
    reviewer_providers: &[String],
) -> ShadowObservation {
    let size_stratum = if loc_added <= SMALL_COMMIT_LOC_THRESHOLD {
        "small".to_string()
    } else {
        "large".to_string()
    };
    let families = distinct_provider_families(reviewer_providers);
    let provider_independence_ok = families.len() >= 2;
    let effective_action = match gate_mode {
        GateMode::Shadow => "record_only_shadow".to_string(),
        GateMode::Enforce => match eligibility.eligibility {
            MergeEligibility::Auto if provider_independence_ok => {
                "enforce_auto_eligible".to_string()
            }
            _ => "enforce_human_only".to_string(),
        },
    };
    ShadowObservation {
        schema: SHADOW_OBSERVATION_SCHEMA.to_string(),
        head_sha: eligibility.head_sha.clone(),
        gate_mode,
        effective_action,
        tier: eligibility.tier,
        computed_eligibility: eligibility.eligibility,
        loc_added,
        size_stratum,
        reviewer_providers: reviewer_providers.to_vec(),
        distinct_provider_families: families,
        provider_independence_ok,
        relaxation_applied: false,
    }
}

pub fn evaluate_stratified_followup_b3(
    stratum: &str,
    samples: usize,
    fixes: usize,
    baseline_bps: u32,
    max_delta_bps: u32,
    min_samples: usize,
) -> StratifiedBreakerAssessment {
    let clamped_fixes = fixes.min(samples);
    let observed_bps = if samples == 0 {
        0
    } else {
        let num = (clamped_fixes as u128).saturating_mul(u128::from(BPS_SCALE));
        u32::try_from(num / (samples as u128)).unwrap_or(BPS_SCALE)
    };
    let threshold_bps = baseline_bps.saturating_add(max_delta_bps).min(BPS_SCALE);
    let status = if samples < min_samples.max(1) {
        StratifiedBreakerStatus::InsufficientSamples
    } else if observed_bps > threshold_bps {
        StratifiedBreakerStatus::Breached
    } else {
        StratifiedBreakerStatus::Healthy
    };
    StratifiedBreakerAssessment {
        stratum: stratum.to_string(),
        samples,
        fixes: clamped_fixes,
        observed_bps,
        baseline_bps,
        max_delta_bps,
        threshold_bps,
        min_samples: min_samples.max(1),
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
            small_observed_rate: 0.0,
            small_null_rate: 0.0,
            large_observed_rate: 0.0,
            large_null_rate: 0.0,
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

    let verdict = if report.summary.logic_commits < min_samples {
        CalibrationVerdict::Inconclusive
    } else {
        CalibrationVerdict::Calibrated
    };

    CalibrationReport {
        schema: CALIBRATE_SCHEMA.to_string(),
        head_sha: report.head_sha.clone(),
        verdict,
        disabled: false,
        min_samples,
        observed_logic_commits: report.summary.logic_commits,
        relaxation_recommended: false,
        relaxation_hold_reason: RELAXATION_HOLD_REASON.to_string(),
        small_stratum_breaker: small_breaker,
        large_stratum_breaker: large_breaker,
        small_observed_rate: report.summary.small_stratum.upper_bound_null_window_rate,
        small_null_rate: report.summary.small_stratum.null_expected_rate,
        large_observed_rate: report.summary.large_stratum.upper_bound_null_window_rate,
        large_null_rate: report.summary.large_stratum.null_expected_rate,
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
