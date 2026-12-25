use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::disposition::is_non_defect_kind;
use crate::eligibility::{MergeEligibility, Principal};
use crate::judge::CoverageTerminal;
use crate::sha256_hex;
use crate::submission::{FindingAge, FindingOutcome, FindingRecord, FindingState};
use crate::tier::RiskTier;

pub const METRICS_SCHEMA: &str = "af-review-gate-metrics/1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RatioMetric {
    pub numerator: u64,
    pub denominator: u64,
    pub ratio: Option<f64>,
}

impl RatioMetric {
    pub fn compute(numerator: u64, denominator: u64) -> Self {
        let ratio = if denominator == 0 {
            None
        } else {
            sanitize_finite((numerator as f64) / (denominator as f64))
        };
        Self {
            numerator,
            denominator,
            ratio,
        }
    }

    pub fn ratio_or_zero(&self) -> f64 {
        self.ratio.unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalScore {
    pub recall: RatioMetric,
    pub spot_recall: RatioMetric,
    pub clean_false_alarm_n3: RatioMetric,
    pub format_compliance: RatioMetric,
    pub total_cases: u64,
    pub excluded_from_recall_cases: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Percentiles {
    pub count: u64,
    pub p50: Option<f64>,
    pub p90: Option<f64>,
    pub p95: Option<f64>,
}

impl Percentiles {
    pub fn from_samples(samples: &[f64]) -> Self {
        let mut sorted: Vec<f64> = samples
            .iter()
            .copied()
            .filter_map(sanitize_finite)
            .collect();
        sorted.sort_by(f64::total_cmp);
        let count = u64::try_from(sorted.len()).unwrap_or(u64::MAX);
        Self {
            count,
            p50: linear_percentile(&sorted, 0.50),
            p90: linear_percentile(&sorted, 0.90),
            p95: linear_percentile(&sorted, 0.95),
        }
    }
}

pub fn linear_percentile(sorted: &[f64], quantile: f64) -> Option<f64> {
    if sorted.is_empty() || !quantile.is_finite() {
        return None;
    }
    if sorted.len() == 1 {
        return sanitize_finite(*sorted.first()?);
    }
    let q = quantile.clamp(0.0, 1.0);
    let max_idx = (sorted.len() - 1) as f64;
    let pos = q * max_idx;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    let lo_val = *sorted.get(lo)?;
    let hi_val = *sorted.get(hi)?;
    sanitize_finite(lo_val * (1.0 - frac) + hi_val * frac)
}

fn sanitize_finite(value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 { Some(0.0) } else { Some(value) }
}

fn default_standard_tier() -> RiskTier {
    RiskTier::Standard
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitMetricsRecord {
    pub unit_id: String,
    #[serde(default = "default_standard_tier")]
    pub tier: RiskTier,
    #[serde(default)]
    pub eligibility: Option<MergeEligibility>,
    #[serde(default)]
    pub auto_merged: bool,
    #[serde(default)]
    pub human_approvals: Vec<Principal>,
    #[serde(default)]
    pub human_decisions: Vec<Principal>,
    #[serde(default)]
    pub human_wait_seconds: Option<u64>,
    #[serde(default)]
    pub human_intervened: bool,
    #[serde(default)]
    pub needs_human: bool,
    #[serde(default)]
    pub round_cap_needs_human: bool,
    #[serde(default)]
    pub main_ci_red: Option<bool>,
    #[serde(default)]
    pub main_ci_green_to_red: bool,
    #[serde(default)]
    pub reverted: bool,
    #[serde(default)]
    pub incident: bool,
    #[serde(default)]
    pub followup_fix_within_14d: bool,
    #[serde(default)]
    pub non_reviewable_escape_e: bool,
    #[serde(default)]
    pub review_evaluated: bool,
    #[serde(default)]
    pub review_completed_at_epoch_sec: Option<i64>,
    #[serde(default)]
    pub merged_at_epoch_sec: Option<i64>,
    #[serde(default)]
    pub coverage_terminal: Option<CoverageTerminal>,
    #[serde(default)]
    pub first_pass_approved: bool,
    #[serde(default)]
    pub revise_rounds: u32,
    #[serde(default)]
    pub rejection_count: u32,
    #[serde(default)]
    pub total_review_rounds: u32,
    #[serde(default)]
    pub spot_checked: bool,
    #[serde(default)]
    pub spot_problem: bool,
    #[serde(default)]
    pub findings: Vec<FindingRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_loc: Option<usize>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub shadow_observation: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub would_be_auto: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_resolved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_pair_kind: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub same_provider_duplicate: bool,
}

pub type MetricUnit = UnitMetricsRecord;

impl Default for UnitMetricsRecord {
    fn default() -> Self {
        Self {
            unit_id: String::new(),
            tier: RiskTier::Standard,
            eligibility: None,
            auto_merged: false,
            human_approvals: Vec::new(),
            human_decisions: Vec::new(),
            human_wait_seconds: None,
            human_intervened: false,
            needs_human: false,
            round_cap_needs_human: false,
            main_ci_red: None,
            main_ci_green_to_red: false,
            reverted: false,
            incident: false,
            followup_fix_within_14d: false,
            non_reviewable_escape_e: false,
            review_evaluated: false,
            review_completed_at_epoch_sec: None,
            merged_at_epoch_sec: None,
            coverage_terminal: None,
            first_pass_approved: false,
            revise_rounds: 0,
            rejection_count: 0,
            total_review_rounds: 0,
            spot_checked: false,
            spot_problem: false,
            findings: Vec::new(),
            diff_loc: None,
            shadow_observation: false,
            would_be_auto: false,
            outcome_resolved: None,
            reviewer_pair_kind: None,
            same_provider_duplicate: false,
        }
    }
}

impl UnitMetricsRecord {
    pub fn valid_human_approval_count(&self) -> u64 {
        let count = self
            .human_approvals
            .iter()
            .filter(|principal| principal.is_valid_af_human())
            .count();
        u64::try_from(count).unwrap_or(u64::MAX)
    }

    pub fn ignored_non_human_approval_count(&self) -> u64 {
        let count = self
            .human_approvals
            .iter()
            .filter(|principal| !principal.is_valid_af_human())
            .count();
        u64::try_from(count).unwrap_or(u64::MAX)
    }

    pub fn valid_human_decision_count(&self) -> u64 {
        let count = self
            .human_decisions
            .iter()
            .filter(|principal| principal.is_valid_af_human())
            .count();
        u64::try_from(count).unwrap_or(u64::MAX)
    }

    pub fn ignored_non_human_decision_count(&self) -> u64 {
        let count = self
            .human_decisions
            .iter()
            .filter(|principal| !principal.is_valid_af_human())
            .count();
        u64::try_from(count).unwrap_or(u64::MAX)
    }

    pub fn is_human_intervened(&self) -> bool {
        let required_human = self.needs_human
            || self.round_cap_needs_human
            || self.eligibility == Some(MergeEligibility::HumanOnly);
        let had_human_action = self.human_intervened
            || self.valid_human_approval_count() > 0
            || self.valid_human_decision_count() > 0;
        required_human && had_human_action
    }

    pub fn is_review_participated(&self) -> bool {
        if self.is_review_completed_after_merge() {
            return false;
        }
        self.review_evaluated
            || self.coverage_terminal.is_some()
            || self.first_pass_approved
            || self.revise_rounds > 0
            || self.total_review_rounds > 0
            || self.round_cap_needs_human
    }

    pub fn is_accepted_approved(&self) -> bool {
        self.is_review_participated()
            && !self.needs_human
            && !self.round_cap_needs_human
            && self.coverage_terminal == Some(CoverageTerminal::Complete)
    }

    pub fn is_review_completed_after_merge(&self) -> bool {
        matches!(
            (self.review_completed_at_epoch_sec, self.merged_at_epoch_sec),
            (Some(reviewed_at), Some(merged_at)) if reviewed_at > merged_at
        )
    }

    pub fn is_unreviewed_merge(&self) -> bool {
        self.is_review_completed_after_merge()
            || (!self.review_evaluated && self.coverage_terminal.is_none())
            || self.coverage_terminal == Some(CoverageTerminal::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanChangeSample {
    pub sample_id: String,
    pub had_grounded_blocking_or_major: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsInput {
    #[serde(default)]
    pub units: Vec<UnitMetricsRecord>,
    #[serde(default)]
    pub extra_findings: Vec<FindingRecord>,
    #[serde(default)]
    pub clean_change_samples: Option<Vec<CleanChangeSample>>,
}

impl MetricsInput {
    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HumanCountMetric {
    pub total_valid: u64,
    pub ignored_non_human: u64,
    pub merged_units: u64,
    pub mean: Option<f64>,
    pub percentiles: Percentiles,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HumanTimeMetrics {
    pub h1_human_approvals_per_unit: HumanCountMetric,
    pub h2_human_decisions_per_unit: HumanCountMetric,
    pub h3_human_wait_seconds: Percentiles,
    pub h4_human_intervened_ratio: RatioMetric,
    pub h4_by_tier: BTreeMap<String, RatioMetric>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuardrailMetrics {
    pub gr1_revert_ratio: RatioMetric,
    pub gr2_main_ci_red_ratio: RatioMetric,
    pub gr3_followup_fix_14d_ratio: RatioMetric,
    pub gr3_excluded_non_reviewable_escapes: u64,
    pub gr4_spot_check_problem_ratio: RatioMetric,
    pub unreviewed_merge_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindingAgeDistribution {
    pub total_findings: u64,
    pub new_since_last_review: RatioMetric,
    pub present_at_first_review: RatioMetric,
    pub pre_existing: RatioMetric,
    pub later_round_non_new_ratio: RatioMetric,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConvergenceMetrics {
    pub reviewed_units: u64,
    pub accepted_approved_units: u64,
    pub c1_within_one_revise_ratio: RatioMetric,
    pub c2_five_plus_rounds_ratio: RatioMetric,
    pub c3_mean_revise_rounds: Option<f64>,
    pub c3_total_revise_rounds: u64,
    pub c3_total_rejections_excluded: u64,
    pub c4_finding_age_distribution: FindingAgeDistribution,
    pub first_pass_approve_ratio: RatioMetric,
    pub round_cap_needs_human_ratio: RatioMetric,
    pub coverage_completion_ratio: RatioMetric,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutcomeDistribution {
    pub fixed: u64,
    pub reviewer_wrong: u64,
    pub intentional: u64,
    pub not_worth_fixing: u64,
    pub closed_without_outcome: u64,
    pub open_at_merge: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoiseMetrics {
    pub n1_outcome_counts: OutcomeDistribution,
    pub n1_disposition_recorded_ratio: RatioMetric,
    pub n1_blocking_major_disposition_recorded_ratio: RatioMetric,
    pub non_defect_finding_share: RatioMetric,
    pub n2_overall_noise_ratio: RatioMetric,
    pub n2_dual_corroborated_noise_ratio: RatioMetric,
    pub n2_single_reviewer_noise_ratio: RatioMetric,
    pub n2_corroboration_gap: Option<f64>,
    pub n3_clean_change_false_alarm_ratio: Option<RatioMetric>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricsReport {
    pub schema: String,
    pub units_count: u64,
    pub human_time: HumanTimeMetrics,
    pub guardrails: GuardrailMetrics,
    pub convergence: ConvergenceMetrics,
    pub noise: NoiseMetrics,
    pub inputs_sha256: String,
}

impl MetricsReport {
    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

pub fn parse_metrics_input_json(raw: &str) -> Result<MetricsInput, String> {
    let input: MetricsInput =
        serde_json::from_str(raw).map_err(|err| format!("invalid metrics input JSON: {err}"))?;
    let mut seen_unit_ids: BTreeSet<&str> = BTreeSet::new();
    for unit in &input.units {
        let id = unit.unit_id.trim();
        if id.is_empty() {
            return Err("unit_id must not be blank".to_string());
        }
        if !seen_unit_ids.insert(id) {
            return Err(format!("duplicate unit_id '{id}' in metrics input"));
        }
    }
    if let Some(samples) = input.clean_change_samples.as_ref() {
        let mut seen_sample_ids: BTreeSet<&str> = BTreeSet::new();
        for sample in samples {
            let id = sample.sample_id.trim();
            if id.is_empty() {
                return Err("clean_change_samples sample_id must not be blank".to_string());
            }
            if !seen_sample_ids.insert(id) {
                return Err(format!("duplicate clean_change_samples sample_id '{id}'"));
            }
        }
    }
    Ok(input)
}

pub fn compute_metrics(input: &MetricsInput) -> MetricsReport {
    let units_count = u64::try_from(input.units.len()).unwrap_or(u64::MAX);

    let mut total_valid_human_approvals = 0u64;
    let mut ignored_non_human_approvals = 0u64;
    let mut total_valid_human_decisions = 0u64;
    let mut ignored_non_human_decisions = 0u64;
    let mut approval_samples: Vec<f64> = Vec::with_capacity(input.units.len());
    let mut decision_samples: Vec<f64> = Vec::with_capacity(input.units.len());
    let mut wait_samples: Vec<f64> = Vec::new();
    let mut human_intervened_count = 0u64;

    let mut tier_totals: BTreeMap<&'static str, (u64, u64)> = BTreeMap::from([
        ("low", (0, 0)),
        ("standard", (0, 0)),
        ("human_required", (0, 0)),
    ]);

    let mut revert_count = 0u64;
    let mut ci_red_count = 0u64;
    let mut ci_total_count = 0u64;
    let mut gr3_eligible_units = 0u64;
    let mut followup_fix_14d_count = 0u64;
    let mut excluded_non_reviewable_escapes = 0u64;
    let mut unreviewed_merge_count = 0u64;
    let mut spot_checked_count = 0u64;
    let mut spot_problem_count = 0u64;

    let mut reviewed_units = 0u64;
    let mut accepted_approved_units = 0u64;
    let mut complete_reviews_count = 0u64;
    let mut first_pass_count = 0u64;
    let mut within_one_revise_count = 0u64;
    let mut total_revise_rounds_passed = 0u64;
    let mut total_rejections_excluded = 0u64;
    let mut five_plus_rounds_count = 0u64;
    let mut round_cap_needs_human_count = 0u64;

    for unit in &input.units {
        let valid_approvals = unit.valid_human_approval_count();
        let ignored_approvals = unit.ignored_non_human_approval_count();
        let valid_decisions = unit.valid_human_decision_count();
        let ignored_decisions = unit.ignored_non_human_decision_count();

        total_valid_human_approvals = total_valid_human_approvals.saturating_add(valid_approvals);
        ignored_non_human_approvals = ignored_non_human_approvals.saturating_add(ignored_approvals);
        total_valid_human_decisions = total_valid_human_decisions.saturating_add(valid_decisions);
        ignored_non_human_decisions = ignored_non_human_decisions.saturating_add(ignored_decisions);
        approval_samples.push(valid_approvals as f64);
        decision_samples.push(valid_decisions as f64);

        if let Some(wait_secs) = unit.human_wait_seconds {
            wait_samples.push(wait_secs as f64);
        }

        let intervened = unit.is_human_intervened();
        if intervened {
            human_intervened_count = human_intervened_count.saturating_add(1);
        }

        let tier_key = match unit.tier {
            RiskTier::Low => "low",
            RiskTier::Standard => "standard",
            RiskTier::HumanRequired => "human_required",
        };
        if let Some((num, den)) = tier_totals.get_mut(tier_key) {
            *den = den.saturating_add(1);
            if intervened {
                *num = num.saturating_add(1);
            }
        }

        if unit.reverted {
            revert_count = revert_count.saturating_add(1);
        }

        if let Some(is_red) = unit.main_ci_red {
            ci_total_count = ci_total_count.saturating_add(1);
            if is_red {
                ci_red_count = ci_red_count.saturating_add(1);
            }
        }

        if unit.non_reviewable_escape_e {
            excluded_non_reviewable_escapes = excluded_non_reviewable_escapes.saturating_add(1);
        } else {
            gr3_eligible_units = gr3_eligible_units.saturating_add(1);
            if unit.followup_fix_within_14d {
                followup_fix_14d_count = followup_fix_14d_count.saturating_add(1);
            }
        }

        if unit.is_unreviewed_merge() {
            unreviewed_merge_count = unreviewed_merge_count.saturating_add(1);
        }

        if unit.spot_checked {
            spot_checked_count = spot_checked_count.saturating_add(1);
            if unit.spot_problem {
                spot_problem_count = spot_problem_count.saturating_add(1);
            }
        }

        total_rejections_excluded =
            total_rejections_excluded.saturating_add(u64::from(unit.rejection_count));

        if unit.is_review_participated() {
            reviewed_units = reviewed_units.saturating_add(1);
            if unit.coverage_terminal == Some(CoverageTerminal::Complete) {
                complete_reviews_count = complete_reviews_count.saturating_add(1);
            }
            if unit.is_accepted_approved() {
                accepted_approved_units = accepted_approved_units.saturating_add(1);
                total_revise_rounds_passed =
                    total_revise_rounds_passed.saturating_add(u64::from(unit.revise_rounds));
                if unit.revise_rounds <= 1 {
                    within_one_revise_count = within_one_revise_count.saturating_add(1);
                }
                if unit.first_pass_approved && unit.revise_rounds == 0 {
                    first_pass_count = first_pass_count.saturating_add(1);
                }
            }
            let effective_rounds = if unit.total_review_rounds > 0 {
                unit.total_review_rounds
            } else {
                unit.revise_rounds.saturating_add(1)
            };
            if effective_rounds >= 5 {
                five_plus_rounds_count = five_plus_rounds_count.saturating_add(1);
            }
            if unit.round_cap_needs_human {
                round_cap_needs_human_count = round_cap_needs_human_count.saturating_add(1);
            }
        }
    }

    let h1_mean = if units_count == 0 {
        None
    } else {
        sanitize_finite((total_valid_human_approvals as f64) / (units_count as f64))
    };
    let h2_mean = if units_count == 0 {
        None
    } else {
        sanitize_finite((total_valid_human_decisions as f64) / (units_count as f64))
    };

    let h4_by_tier: BTreeMap<String, RatioMetric> = tier_totals
        .into_iter()
        .map(|(tier, (num, den))| (tier.to_string(), RatioMetric::compute(num, den)))
        .collect();

    let human_time = HumanTimeMetrics {
        h1_human_approvals_per_unit: HumanCountMetric {
            total_valid: total_valid_human_approvals,
            ignored_non_human: ignored_non_human_approvals,
            merged_units: units_count,
            mean: h1_mean,
            percentiles: Percentiles::from_samples(&approval_samples),
        },
        h2_human_decisions_per_unit: HumanCountMetric {
            total_valid: total_valid_human_decisions,
            ignored_non_human: ignored_non_human_decisions,
            merged_units: units_count,
            mean: h2_mean,
            percentiles: Percentiles::from_samples(&decision_samples),
        },
        h3_human_wait_seconds: Percentiles::from_samples(&wait_samples),
        h4_human_intervened_ratio: RatioMetric::compute(human_intervened_count, units_count),
        h4_by_tier,
    };

    let guardrails = GuardrailMetrics {
        gr1_revert_ratio: RatioMetric::compute(revert_count, units_count),
        gr2_main_ci_red_ratio: RatioMetric::compute(ci_red_count, ci_total_count),
        gr3_followup_fix_14d_ratio: RatioMetric::compute(
            followup_fix_14d_count,
            gr3_eligible_units,
        ),
        gr3_excluded_non_reviewable_escapes: excluded_non_reviewable_escapes,
        gr4_spot_check_problem_ratio: RatioMetric::compute(spot_problem_count, spot_checked_count),
        unreviewed_merge_count,
    };

    let mut total_findings = 0u64;
    let mut age_new = 0u64;
    let mut age_first = 0u64;
    let mut age_pre = 0u64;
    let mut later_round_total = 0u64;
    let mut later_round_non_new = 0u64;

    let mut non_defect_findings = 0u64;
    let mut outcome_counts = OutcomeDistribution::default();
    let mut closed_total = 0u64;
    let mut closed_with_outcome = 0u64;
    let mut blocking_major_total = 0u64;
    let mut blocking_major_recorded = 0u64;
    let mut noise_total = 0u64;
    let mut dual_closed = 0u64;
    let mut dual_noise = 0u64;
    let mut single_closed = 0u64;
    let mut single_noise = 0u64;

    let all_findings = input
        .units
        .iter()
        .flat_map(|unit| unit.findings.iter())
        .chain(input.extra_findings.iter());

    for rec in all_findings {
        total_findings = total_findings.saturating_add(1);
        match rec.age {
            FindingAge::NewSinceLastReview => age_new = age_new.saturating_add(1),
            FindingAge::PresentAtFirstReview => age_first = age_first.saturating_add(1),
            FindingAge::PreExisting => age_pre = age_pre.saturating_add(1),
        }
        if rec.first_round >= 2 {
            later_round_total = later_round_total.saturating_add(1);
            if matches!(
                rec.age,
                FindingAge::PresentAtFirstReview | FindingAge::PreExisting
            ) {
                later_round_non_new = later_round_non_new.saturating_add(1);
            }
        }

        if is_non_defect_kind(rec.kind) {
            non_defect_findings = non_defect_findings.saturating_add(1);
        }

        let is_blocking_major = rec.requires_closer_approval();
        if is_blocking_major {
            blocking_major_total = blocking_major_total.saturating_add(1);
        }

        match rec.state {
            FindingState::Open => {
                outcome_counts.open_at_merge = outcome_counts.open_at_merge.saturating_add(1);
            }
            FindingState::Closed => {
                closed_total = closed_total.saturating_add(1);
                if let Some(outcome) = rec.outcome {
                    closed_with_outcome = closed_with_outcome.saturating_add(1);
                    if is_blocking_major && rec.closed_by.is_some() {
                        blocking_major_recorded = blocking_major_recorded.saturating_add(1);
                    }
                    let is_noise = match outcome {
                        FindingOutcome::Fixed => {
                            outcome_counts.fixed = outcome_counts.fixed.saturating_add(1);
                            false
                        }
                        FindingOutcome::ReviewerWrong => {
                            outcome_counts.reviewer_wrong =
                                outcome_counts.reviewer_wrong.saturating_add(1);
                            true
                        }
                        FindingOutcome::Intentional => {
                            outcome_counts.intentional =
                                outcome_counts.intentional.saturating_add(1);
                            true
                        }
                        FindingOutcome::NotWorthFixing => {
                            outcome_counts.not_worth_fixing =
                                outcome_counts.not_worth_fixing.saturating_add(1);
                            true
                        }
                    };

                    if is_noise {
                        noise_total = noise_total.saturating_add(1);
                    }
                    if rec.corroborated_by >= 1 {
                        dual_closed = dual_closed.saturating_add(1);
                        if is_noise {
                            dual_noise = dual_noise.saturating_add(1);
                        }
                    } else {
                        single_closed = single_closed.saturating_add(1);
                        if is_noise {
                            single_noise = single_noise.saturating_add(1);
                        }
                    }
                } else {
                    outcome_counts.closed_without_outcome =
                        outcome_counts.closed_without_outcome.saturating_add(1);
                }
            }
        }
    }

    let c3_mean_revise_rounds = if accepted_approved_units == 0 {
        None
    } else {
        sanitize_finite((total_revise_rounds_passed as f64) / (accepted_approved_units as f64))
    };

    let convergence = ConvergenceMetrics {
        reviewed_units,
        accepted_approved_units,
        c1_within_one_revise_ratio: RatioMetric::compute(within_one_revise_count, reviewed_units),
        c2_five_plus_rounds_ratio: RatioMetric::compute(five_plus_rounds_count, reviewed_units),
        c3_mean_revise_rounds,
        c3_total_revise_rounds: total_revise_rounds_passed,
        c3_total_rejections_excluded: total_rejections_excluded,
        c4_finding_age_distribution: FindingAgeDistribution {
            total_findings,
            new_since_last_review: RatioMetric::compute(age_new, total_findings),
            present_at_first_review: RatioMetric::compute(age_first, total_findings),
            pre_existing: RatioMetric::compute(age_pre, total_findings),
            later_round_non_new_ratio: RatioMetric::compute(later_round_non_new, later_round_total),
        },
        first_pass_approve_ratio: RatioMetric::compute(first_pass_count, units_count),
        round_cap_needs_human_ratio: RatioMetric::compute(
            round_cap_needs_human_count,
            reviewed_units,
        ),
        coverage_completion_ratio: RatioMetric::compute(complete_reviews_count, reviewed_units),
    };

    let n2_dual = RatioMetric::compute(dual_noise, dual_closed);
    let n2_single = RatioMetric::compute(single_noise, single_closed);
    let n2_corroboration_gap = match (n2_single.ratio, n2_dual.ratio) {
        (Some(single), Some(dual)) => sanitize_finite(single - dual),
        _ => None,
    };

    let n3_clean_change_false_alarm_ratio = input.clean_change_samples.as_ref().map(|samples| {
        let total = u64::try_from(samples.len()).unwrap_or(u64::MAX);
        let false_alarms = u64::try_from(
            samples
                .iter()
                .filter(|sample| sample.had_grounded_blocking_or_major)
                .count(),
        )
        .unwrap_or(u64::MAX);
        RatioMetric::compute(false_alarms, total)
    });

    let noise = NoiseMetrics {
        n1_outcome_counts: outcome_counts,
        n1_disposition_recorded_ratio: RatioMetric::compute(closed_with_outcome, closed_total),
        n1_blocking_major_disposition_recorded_ratio: RatioMetric::compute(
            blocking_major_recorded,
            blocking_major_total,
        ),
        non_defect_finding_share: RatioMetric::compute(non_defect_findings, total_findings),
        n2_overall_noise_ratio: RatioMetric::compute(noise_total, closed_with_outcome),
        n2_dual_corroborated_noise_ratio: n2_dual,
        n2_single_reviewer_noise_ratio: n2_single,
        n2_corroboration_gap,
        n3_clean_change_false_alarm_ratio,
    };

    MetricsReport {
        schema: METRICS_SCHEMA.to_string(),
        units_count,
        human_time,
        guardrails,
        convergence,
        noise,
        inputs_sha256: input.canonical_sha256(),
    }
}
