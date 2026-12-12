use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::eligibility::{EligibilityInput, EligibilityReport, MergeEligibility, Principal};
use crate::metrics::MetricsInput;
use crate::sha256_hex;

pub const BREAKER_SCHEMA: &str = "af-review-gate-breaker/1";
pub const BPS_SCALE: u32 = 10_000;

pub const DEFAULT_REVERT_WINDOW_SIZE: u64 = 20;
pub const DEFAULT_MAX_AUTO_MERGE_REVERTS: u64 = 1;
pub const DEFAULT_MAX_MAIN_CI_GREEN_TO_RED: u64 = 1;
pub const DEFAULT_FOLLOWUP_FIX_MIN_SAMPLES: u64 = 20;
pub const DEFAULT_SHADOW_FOLLOWUP_FIX_BASELINE_BPS: u32 = 5_400;
pub const DEFAULT_MAX_FOLLOWUP_FIX_DELTA_BPS: u32 = 1_000;
pub const DEFAULT_SPOT_CHECK_WINDOW_SIZE: u64 = 10;
pub const DEFAULT_MAX_SPOT_CHECK_PROBLEMS: u64 = 2;
pub const DEFAULT_MAX_UNJUDGED_AUTO_MERGES: u64 = 1;
pub const DEFAULT_PHASE2_MIN_MAIN_CI_WINDOW: u64 = 20;
pub const DEFAULT_PHASE2_MAX_MAIN_CI_RED_BPS: u32 = 1_000;
pub const STRATIFIED_SMALL_MAX_LOC: usize = 949;
pub const DEFAULT_STRATIFIED_FOLLOWUP_MIN_SAMPLES: u64 = 100;
pub const DEFAULT_STRATIFIED_FOLLOWUP_DELTA_BPS: u32 = 1_000;

fn default_revert_window_size() -> u64 {
    DEFAULT_REVERT_WINDOW_SIZE
}

fn default_max_auto_merge_reverts() -> u64 {
    DEFAULT_MAX_AUTO_MERGE_REVERTS
}

fn default_max_main_ci_green_to_red() -> u64 {
    DEFAULT_MAX_MAIN_CI_GREEN_TO_RED
}

fn default_followup_fix_min_samples() -> u64 {
    DEFAULT_FOLLOWUP_FIX_MIN_SAMPLES
}

fn default_shadow_followup_fix_baseline_bps() -> u32 {
    DEFAULT_SHADOW_FOLLOWUP_FIX_BASELINE_BPS
}

fn default_max_followup_fix_delta_bps() -> u32 {
    DEFAULT_MAX_FOLLOWUP_FIX_DELTA_BPS
}

fn default_spot_check_window_size() -> u64 {
    DEFAULT_SPOT_CHECK_WINDOW_SIZE
}

fn default_max_spot_check_problems() -> u64 {
    DEFAULT_MAX_SPOT_CHECK_PROBLEMS
}

fn default_max_unjudged_auto_merges() -> u64 {
    DEFAULT_MAX_UNJUDGED_AUTO_MERGES
}

fn default_phase2_min_main_ci_window() -> u64 {
    DEFAULT_PHASE2_MIN_MAIN_CI_WINDOW
}

fn default_phase2_max_main_ci_red_bps() -> u32 {
    DEFAULT_PHASE2_MAX_MAIN_CI_RED_BPS
}

fn default_stratified_followup_min_samples() -> u64 {
    DEFAULT_STRATIFIED_FOLLOWUP_MIN_SAMPLES
}

fn default_stratified_followup_delta_bps() -> u32 {
    DEFAULT_STRATIFIED_FOLLOWUP_DELTA_BPS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeStratum {
    Small,
    Large,
}

impl SizeStratum {
    pub fn from_diff_loc(diff_loc: usize) -> Self {
        if diff_loc <= STRATIFIED_SMALL_MAX_LOC {
            Self::Small
        } else {
            Self::Large
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Large => "large",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StratumFollowupThreshold {
    #[serde(default)]
    pub baseline_bps: Option<u32>,
    #[serde(default = "default_stratified_followup_min_samples")]
    pub min_samples: u64,
    #[serde(default = "default_stratified_followup_delta_bps")]
    pub delta_bps: u32,
}

impl StratumFollowupThreshold {
    pub fn validate(&self, label: &str) -> Result<(), String> {
        if self.min_samples == 0 {
            return Err(format!("breaker.{label}.min_samples must be >= 1"));
        }
        if let Some(baseline_bps) = self.baseline_bps
            && baseline_bps > BPS_SCALE
        {
            return Err(format!(
                "breaker.{label}.baseline_bps ({baseline_bps}) must be <= {BPS_SCALE}"
            ));
        }
        if self.delta_bps > BPS_SCALE {
            return Err(format!(
                "breaker.{label}.delta_bps ({}) must be <= {BPS_SCALE}",
                self.delta_bps
            ));
        }
        Ok(())
    }
}

fn default_small_followup_threshold() -> StratumFollowupThreshold {
    StratumFollowupThreshold {
        baseline_bps: None,
        min_samples: default_stratified_followup_min_samples(),
        delta_bps: default_stratified_followup_delta_bps(),
    }
}

fn default_large_followup_threshold() -> StratumFollowupThreshold {
    StratumFollowupThreshold {
        baseline_bps: None,
        min_samples: default_stratified_followup_min_samples(),
        delta_bps: default_stratified_followup_delta_bps(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerThresholds {
    #[serde(default = "default_revert_window_size")]
    pub revert_window_size: u64,
    #[serde(default = "default_max_auto_merge_reverts")]
    pub max_auto_merge_reverts: u64,
    #[serde(default = "default_max_main_ci_green_to_red")]
    pub max_main_ci_green_to_red: u64,
    #[serde(default = "default_followup_fix_min_samples")]
    pub followup_fix_min_samples: u64,
    #[serde(default = "default_shadow_followup_fix_baseline_bps")]
    pub shadow_followup_fix_baseline_bps: u32,
    #[serde(default = "default_max_followup_fix_delta_bps")]
    pub max_followup_fix_delta_bps: u32,
    #[serde(default = "default_spot_check_window_size")]
    pub spot_check_window_size: u64,
    #[serde(default = "default_max_spot_check_problems")]
    pub max_spot_check_problems: u64,
    #[serde(default = "default_max_unjudged_auto_merges")]
    pub max_unjudged_auto_merges: u64,
    #[serde(default = "default_phase2_min_main_ci_window")]
    pub phase2_min_main_ci_window: u64,
    #[serde(default = "default_phase2_max_main_ci_red_bps")]
    pub phase2_max_main_ci_red_bps: u32,
    #[serde(default = "default_small_followup_threshold")]
    pub small_followup: StratumFollowupThreshold,
    #[serde(default = "default_large_followup_threshold")]
    pub large_followup: StratumFollowupThreshold,
}

impl Default for BreakerThresholds {
    fn default() -> Self {
        Self {
            revert_window_size: default_revert_window_size(),
            max_auto_merge_reverts: default_max_auto_merge_reverts(),
            max_main_ci_green_to_red: default_max_main_ci_green_to_red(),
            followup_fix_min_samples: default_followup_fix_min_samples(),
            shadow_followup_fix_baseline_bps: default_shadow_followup_fix_baseline_bps(),
            max_followup_fix_delta_bps: default_max_followup_fix_delta_bps(),
            spot_check_window_size: default_spot_check_window_size(),
            max_spot_check_problems: default_max_spot_check_problems(),
            max_unjudged_auto_merges: default_max_unjudged_auto_merges(),
            phase2_min_main_ci_window: default_phase2_min_main_ci_window(),
            phase2_max_main_ci_red_bps: default_phase2_max_main_ci_red_bps(),
            small_followup: default_small_followup_threshold(),
            large_followup: default_large_followup_threshold(),
        }
    }
}

impl BreakerThresholds {
    pub fn validate(&self) -> Result<(), String> {
        if self.revert_window_size == 0 {
            return Err("breaker.revert_window_size must be >= 1".to_string());
        }
        if self.max_auto_merge_reverts == 0 {
            return Err("breaker.max_auto_merge_reverts must be >= 1".to_string());
        }
        if self.max_auto_merge_reverts > self.revert_window_size {
            return Err(format!(
                "breaker.max_auto_merge_reverts ({}) must be <= revert_window_size ({})",
                self.max_auto_merge_reverts, self.revert_window_size
            ));
        }
        if self.max_main_ci_green_to_red == 0 {
            return Err("breaker.max_main_ci_green_to_red must be >= 1".to_string());
        }
        if self.followup_fix_min_samples == 0 {
            return Err("breaker.followup_fix_min_samples must be >= 1".to_string());
        }
        if self.shadow_followup_fix_baseline_bps > BPS_SCALE {
            return Err(format!(
                "breaker.shadow_followup_fix_baseline_bps ({}) must be <= {BPS_SCALE}",
                self.shadow_followup_fix_baseline_bps
            ));
        }
        if self.max_followup_fix_delta_bps > BPS_SCALE {
            return Err(format!(
                "breaker.max_followup_fix_delta_bps ({}) must be <= {BPS_SCALE}",
                self.max_followup_fix_delta_bps
            ));
        }
        if self.spot_check_window_size == 0 {
            return Err("breaker.spot_check_window_size must be >= 1".to_string());
        }
        if self.max_spot_check_problems == 0 {
            return Err("breaker.max_spot_check_problems must be >= 1".to_string());
        }
        if self.max_spot_check_problems > self.spot_check_window_size {
            return Err(format!(
                "breaker.max_spot_check_problems ({}) must be <= spot_check_window_size ({})",
                self.max_spot_check_problems, self.spot_check_window_size
            ));
        }
        if self.max_unjudged_auto_merges == 0 {
            return Err("breaker.max_unjudged_auto_merges must be >= 1".to_string());
        }
        if self.phase2_min_main_ci_window == 0 {
            return Err("breaker.phase2_min_main_ci_window must be >= 1".to_string());
        }
        if self.phase2_max_main_ci_red_bps > BPS_SCALE {
            return Err(format!(
                "breaker.phase2_max_main_ci_red_bps ({}) must be <= {BPS_SCALE}",
                self.phase2_max_main_ci_red_bps
            ));
        }
        self.small_followup.validate("small_followup")?;
        self.large_followup.validate("large_followup")?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerMetricsSnapshot {
    #[serde(default)]
    pub auto_merge_window_total: u64,
    #[serde(default)]
    pub auto_merge_reverts_in_window: u64,
    #[serde(default)]
    pub main_ci_green_to_red_transitions: u64,
    #[serde(default)]
    pub main_ci_window_total: u64,
    #[serde(default)]
    pub main_ci_red_count: u64,
    #[serde(default)]
    pub auto_merge_followup_window: u64,
    #[serde(default)]
    pub auto_merge_followup_fixes: u64,
    #[serde(default)]
    pub spot_check_window_total: u64,
    #[serde(default)]
    pub spot_check_problems: u64,
    #[serde(default)]
    pub unjudged_auto_merges: u64,
    #[serde(default)]
    pub small_followup_window: u64,
    #[serde(default)]
    pub small_followup_fixes: u64,
    #[serde(default)]
    pub large_followup_window: u64,
    #[serde(default)]
    pub large_followup_fixes: u64,
    #[serde(default)]
    pub shadow_small_followup_window: u64,
    #[serde(default)]
    pub shadow_small_followup_fixes: u64,
    #[serde(default)]
    pub shadow_large_followup_window: u64,
    #[serde(default)]
    pub shadow_large_followup_fixes: u64,
}

impl BreakerMetricsSnapshot {
    pub fn healthy_default() -> Self {
        Self {
            auto_merge_window_total: DEFAULT_REVERT_WINDOW_SIZE,
            auto_merge_reverts_in_window: 0,
            main_ci_green_to_red_transitions: 0,
            main_ci_window_total: DEFAULT_PHASE2_MIN_MAIN_CI_WINDOW,
            main_ci_red_count: 0,
            auto_merge_followup_window: DEFAULT_FOLLOWUP_FIX_MIN_SAMPLES,
            auto_merge_followup_fixes: 0,
            spot_check_window_total: DEFAULT_SPOT_CHECK_WINDOW_SIZE,
            spot_check_problems: 0,
            unjudged_auto_merges: 0,
            small_followup_window: 0,
            small_followup_fixes: 0,
            large_followup_window: 0,
            large_followup_fixes: 0,
            shadow_small_followup_window: 0,
            shadow_small_followup_fixes: 0,
            shadow_large_followup_window: 0,
            shadow_large_followup_fixes: 0,
        }
    }
}

pub fn snapshot_from_metrics_input(
    input: &MetricsInput,
    thresholds: &BreakerThresholds,
) -> BreakerMetricsSnapshot {
    let auto_units: Vec<_> = input.units.iter().filter(|u| u.auto_merged).collect();
    let revert_window_len = usize::try_from(thresholds.revert_window_size).unwrap_or(usize::MAX);
    let recent_auto = tail_slice(&auto_units, revert_window_len);

    let auto_merge_window_total = u64::try_from(recent_auto.len()).unwrap_or(u64::MAX);
    let auto_merge_reverts_in_window =
        u64::try_from(recent_auto.iter().filter(|u| u.reverted).count()).unwrap_or(u64::MAX);
    let main_ci_green_to_red_transitions = u64::try_from(
        recent_auto
            .iter()
            .filter(|u| u.main_ci_green_to_red)
            .count(),
    )
    .unwrap_or(u64::MAX);
    let unjudged_auto_merges = u64::try_from(
        recent_auto
            .iter()
            .filter(|u| u.is_unreviewed_merge())
            .count(),
    )
    .unwrap_or(u64::MAX);

    let ci_units: Vec<_> = input.units.iter().filter_map(|u| u.main_ci_red).collect();
    let ci_window_len = usize::try_from(thresholds.phase2_min_main_ci_window).unwrap_or(usize::MAX);
    let recent_ci = tail_slice(&ci_units, ci_window_len);
    let main_ci_window_total = u64::try_from(recent_ci.len()).unwrap_or(u64::MAX);
    let main_ci_red_count =
        u64::try_from(recent_ci.iter().filter(|&&is_red| is_red).count()).unwrap_or(u64::MAX);

    let reviewable_auto: Vec<_> = auto_units
        .iter()
        .copied()
        .filter(|u| !u.non_reviewable_escape_e && u.outcome_resolved != Some(false))
        .collect();
    let auto_merge_followup_window = u64::try_from(reviewable_auto.len()).unwrap_or(u64::MAX);
    let auto_merge_followup_fixes = u64::try_from(
        reviewable_auto
            .iter()
            .filter(|u| u.followup_fix_within_14d)
            .count(),
    )
    .unwrap_or(u64::MAX);

    let mut small_followup_window = 0u64;
    let mut small_followup_fixes = 0u64;
    let mut large_followup_window = 0u64;
    let mut large_followup_fixes = 0u64;
    for unit in &reviewable_auto {
        let Some(diff_loc) = unit.diff_loc else {
            continue;
        };
        match SizeStratum::from_diff_loc(diff_loc) {
            SizeStratum::Small => {
                small_followup_window = small_followup_window.saturating_add(1);
                if unit.followup_fix_within_14d {
                    small_followup_fixes = small_followup_fixes.saturating_add(1);
                }
            }
            SizeStratum::Large => {
                large_followup_window = large_followup_window.saturating_add(1);
                if unit.followup_fix_within_14d {
                    large_followup_fixes = large_followup_fixes.saturating_add(1);
                }
            }
        }
    }

    let mut shadow_small_followup_window = 0u64;
    let mut shadow_small_followup_fixes = 0u64;
    let mut shadow_large_followup_window = 0u64;
    let mut shadow_large_followup_fixes = 0u64;
    for unit in input.units.iter().filter(|u| {
        u.shadow_observation && !u.non_reviewable_escape_e && u.outcome_resolved != Some(false)
    }) {
        let Some(diff_loc) = unit.diff_loc else {
            continue;
        };
        match SizeStratum::from_diff_loc(diff_loc) {
            SizeStratum::Small => {
                shadow_small_followup_window = shadow_small_followup_window.saturating_add(1);
                if unit.followup_fix_within_14d {
                    shadow_small_followup_fixes = shadow_small_followup_fixes.saturating_add(1);
                }
            }
            SizeStratum::Large => {
                shadow_large_followup_window = shadow_large_followup_window.saturating_add(1);
                if unit.followup_fix_within_14d {
                    shadow_large_followup_fixes = shadow_large_followup_fixes.saturating_add(1);
                }
            }
        }
    }
    let spot_units: Vec<_> = input.units.iter().filter(|u| u.spot_checked).collect();
    let spot_window_len = usize::try_from(thresholds.spot_check_window_size).unwrap_or(usize::MAX);
    let recent_spot = tail_slice(&spot_units, spot_window_len);
    let spot_check_window_total = u64::try_from(recent_spot.len()).unwrap_or(u64::MAX);
    let spot_check_problems =
        u64::try_from(recent_spot.iter().filter(|u| u.spot_problem).count()).unwrap_or(u64::MAX);

    BreakerMetricsSnapshot {
        auto_merge_window_total,
        auto_merge_reverts_in_window,
        main_ci_green_to_red_transitions,
        main_ci_window_total,
        main_ci_red_count,
        auto_merge_followup_window,
        auto_merge_followup_fixes,
        spot_check_window_total,
        spot_check_problems,
        unjudged_auto_merges,
        small_followup_window,
        small_followup_fixes,
        large_followup_window,
        large_followup_fixes,
        shadow_small_followup_window,
        shadow_small_followup_fixes,
        shadow_large_followup_window,
        shadow_large_followup_fixes,
    }
}

fn tail_slice<T>(items: &[T], max_len: usize) -> &[T] {
    if items.len() <= max_len {
        items
    } else {
        let start = items.len().saturating_sub(max_len);
        &items[start..]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum BreakerCause {
    AutoMergeRevert {
        reverts: u64,
        window_size: u64,
        threshold: u64,
    },
    MainCiGreenToRed {
        transitions: u64,
        threshold: u64,
    },
    FollowupFixRateExceeded {
        fixes: u64,
        window_total: u64,
        baseline_bps: u32,
        max_delta_bps: u32,
    },
    StratifiedFollowupFixRateExceeded {
        stratum: SizeStratum,
        fixes: u64,
        window_total: u64,
        baseline_bps: u32,
        max_delta_bps: u32,
    },
    SpotCheckProblemRateExceeded {
        problems: u64,
        window_total: u64,
        threshold: u64,
    },
    UnjudgedAutoMerge {
        count: u64,
        threshold: u64,
    },
    NoObservations,
    NonMonotonicGeneration {
        previous: u64,
        observed: u64,
    },
    InvalidSnapshotCounts {
        field: String,
        numerator: u64,
        denominator: u64,
    },
}

impl BreakerCause {
    pub fn code_id(&self) -> &'static str {
        match self {
            Self::AutoMergeRevert { .. } => "B-1",
            Self::MainCiGreenToRed { .. } => "B-2",
            Self::FollowupFixRateExceeded { .. } => "B-3",
            Self::StratifiedFollowupFixRateExceeded { .. } => "B-3",
            Self::SpotCheckProblemRateExceeded { .. } => "B-4",
            Self::UnjudgedAutoMerge { .. } => "B-5",
            Self::NoObservations => "NO-OBS",
            Self::NonMonotonicGeneration { .. } => "GEN-ORDER",
            Self::InvalidSnapshotCounts { .. } => "INVALID-COUNTS",
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::AutoMergeRevert {
                reverts,
                window_size,
                threshold,
            } => format!(
                "B-1: auto-merge reverts {reverts}/{window_size} reached threshold {threshold}"
            ),
            Self::MainCiGreenToRed {
                transitions,
                threshold,
            } => format!(
                "B-2: main CI green-to-red transitions {transitions} reached threshold {threshold}"
            ),
            Self::FollowupFixRateExceeded {
                fixes,
                window_total,
                baseline_bps,
                max_delta_bps,
            } => format!(
                "B-3: 14d follow-up fixes {fixes}/{window_total} exceeded baseline_bps {baseline_bps} + delta_bps {max_delta_bps}"
            ),
            Self::StratifiedFollowupFixRateExceeded {
                stratum,
                fixes,
                window_total,
                baseline_bps,
                max_delta_bps,
            } => format!(
                "B-3 ({}): 14d follow-up fixes {fixes}/{window_total} exceeded baseline_bps {baseline_bps} + delta_bps {max_delta_bps}",
                stratum.as_str()
            ),
            Self::SpotCheckProblemRateExceeded {
                problems,
                window_total,
                threshold,
            } => format!(
                "B-4: spot-check problems {problems}/{window_total} reached threshold {threshold}"
            ),
            Self::UnjudgedAutoMerge { count, threshold } => {
                format!("B-5: unjudged auto-merges {count} reached threshold {threshold}")
            }
            Self::NoObservations => {
                "NO-OBS: breaker event history contains zero InputObserved events".to_string()
            }
            Self::NonMonotonicGeneration { previous, observed } => format!(
                "GEN-ORDER: non-monotonic breaker observation generation {observed} <= {previous}"
            ),
            Self::InvalidSnapshotCounts {
                field,
                numerator,
                denominator,
            } => format!(
                "INVALID-COUNTS: snapshot {field} numerator {numerator} exceeds denominator {denominator}"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerState {
    Closed,
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerAck {
    pub principal: Principal,
    pub record_ref: String,
    pub ack_generation: u64,
}

impl BreakerAck {
    pub fn is_valid_human_proof(&self) -> bool {
        self.principal.is_valid_af_human() && !self.record_ref.trim().is_empty()
    }

    pub fn is_valid_for_trip(&self, tripped_generation: u64, latest_generation: u64) -> bool {
        self.is_valid_human_proof()
            && self.ack_generation >= tripped_generation
            && self.ack_generation <= latest_generation
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum AckRejectionReason {
    BreakerNotOpen,
    NonHumanPrincipal,
    BlankRecordRef,
    ReplayedRecordRef {
        record_ref: String,
    },
    StaleAckGeneration {
        ack_generation: u64,
        required_generation: u64,
    },
    FutureAckGeneration {
        ack_generation: u64,
        latest_generation: u64,
    },
    GuardrailStillBreached,
    MissingOrMismatchedPolicyAck {
        expected_trip_id: String,
        policy_breaker_ack: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedAck {
    pub ack: BreakerAck,
    pub reason: AckRejectionReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BreakerEvent {
    InputObserved {
        generation: u64,
        metrics_snapshot: BreakerMetricsSnapshot,
    },
    HumanAck(BreakerAck),
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BreakerHistory {
    #[serde(default)]
    pub events: Vec<BreakerEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakerGuards {
    pub enforce_guardrail_trip: bool,
    pub require_human_ack_to_close: bool,
    pub require_policy_breaker_ack: bool,
    pub require_valid_human_principal: bool,
    pub require_healthy_inputs_on_close: bool,
    pub require_fresh_ack_generation: bool,
    pub reject_replayed_record_ref: bool,
    pub require_observations: bool,
}

impl Default for BreakerGuards {
    fn default() -> Self {
        Self {
            enforce_guardrail_trip: true,
            require_human_ack_to_close: true,
            require_policy_breaker_ack: true,
            require_valid_human_principal: true,
            require_healthy_inputs_on_close: true,
            require_fresh_ack_generation: true,
            reject_replayed_record_ref: true,
            require_observations: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StratumB3Outcome {
    #[default]
    InsufficientSamples,
    BaselineUnconfigured,
    Healthy,
    Breached,
    InvalidCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StratumB3Status {
    pub stratum: SizeStratum,
    pub window_total: u64,
    pub fixes: u64,
    pub min_samples: u64,
    pub baseline_bps: Option<u32>,
    pub delta_bps: u32,
    pub outcome: StratumB3Outcome,
    pub sufficient_samples: bool,
}

impl Default for StratumB3Status {
    fn default() -> Self {
        Self {
            stratum: SizeStratum::Small,
            window_total: 0,
            fixes: 0,
            min_samples: DEFAULT_STRATIFIED_FOLLOWUP_MIN_SAMPLES,
            baseline_bps: None,
            delta_bps: DEFAULT_STRATIFIED_FOLLOWUP_DELTA_BPS,
            outcome: StratumB3Outcome::InsufficientSamples,
            sufficient_samples: false,
        }
    }
}

pub fn evaluate_stratum_b3(
    stratum: SizeStratum,
    window_total: u64,
    fixes: u64,
    threshold: &StratumFollowupThreshold,
) -> StratumB3Status {
    let min_samples = threshold.min_samples.max(1);
    let baseline_bps = threshold.baseline_bps.map(|base| base.min(BPS_SCALE));
    let delta_bps = threshold.delta_bps.min(BPS_SCALE);
    if fixes > window_total {
        return StratumB3Status {
            stratum,
            window_total,
            fixes,
            min_samples,
            baseline_bps,
            delta_bps,
            outcome: StratumB3Outcome::InvalidCounts,
            sufficient_samples: false,
        };
    }
    if window_total < min_samples {
        return StratumB3Status {
            stratum,
            window_total,
            fixes,
            min_samples,
            baseline_bps,
            delta_bps,
            outcome: StratumB3Outcome::InsufficientSamples,
            sufficient_samples: false,
        };
    }
    let Some(base) = baseline_bps else {
        return StratumB3Status {
            stratum,
            window_total,
            fixes,
            min_samples,
            baseline_bps: None,
            delta_bps,
            outcome: StratumB3Outcome::BaselineUnconfigured,
            sufficient_samples: true,
        };
    };
    let limit_bps = base.saturating_add(delta_bps);
    let lhs = u128::from(fixes) * u128::from(BPS_SCALE);
    let rhs = u128::from(window_total) * u128::from(limit_bps);
    let outcome = if lhs > rhs {
        StratumB3Outcome::Breached
    } else {
        StratumB3Outcome::Healthy
    };
    StratumB3Status {
        stratum,
        window_total,
        fixes,
        min_samples,
        baseline_bps: Some(base),
        delta_bps,
        outcome,
        sufficient_samples: true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakerReport {
    pub schema: String,
    pub state: BreakerState,
    pub tripped_generation: Option<u64>,
    pub trip_id: Option<String>,
    pub latest_generation: Option<u64>,
    pub phase2_entry_ci_ready: bool,
    #[serde(default)]
    pub stratified_b3_ready: bool,
    #[serde(default)]
    pub small_stratum_b3: StratumB3Status,
    #[serde(default)]
    pub large_stratum_b3: StratumB3Status,
    #[serde(default)]
    pub shadow_small_stratum_b3: StratumB3Status,
    #[serde(default)]
    pub shadow_large_stratum_b3: StratumB3Status,
    pub causes: Vec<BreakerCause>,
    pub active_breaches: Vec<BreakerCause>,
    pub inputs_sha256: String,
    pub acked_by: Option<BreakerAck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_by_policy_ack: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_acks: Vec<RejectedAck>,
}

impl BreakerReport {
    pub fn is_open(&self) -> bool {
        self.state == BreakerState::Open
    }

    pub fn cause_summaries(&self) -> Vec<String> {
        self.causes.iter().map(BreakerCause::summary).collect()
    }

    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

pub fn parse_breaker_events_json(raw: &str) -> Result<Vec<BreakerEvent>, String> {
    if let Ok(events) = serde_json::from_str::<Vec<BreakerEvent>>(raw) {
        return Ok(events);
    }
    serde_json::from_str::<BreakerHistory>(raw)
        .map(|history| history.events)
        .map_err(|err| format!("invalid breaker events JSON: {err}"))
}

pub fn evaluate_phase2_ci_readiness(
    snapshot: &BreakerMetricsSnapshot,
    thresholds: &BreakerThresholds,
) -> bool {
    let min_window = thresholds.phase2_min_main_ci_window.max(1);
    let max_red_bps = thresholds.phase2_max_main_ci_red_bps.min(BPS_SCALE);
    if snapshot.main_ci_red_count > snapshot.main_ci_window_total {
        return false;
    }
    if snapshot.main_ci_window_total < min_window {
        return false;
    }
    let lhs = u128::from(snapshot.main_ci_red_count) * u128::from(BPS_SCALE);
    let rhs = u128::from(snapshot.main_ci_window_total) * u128::from(max_red_bps);
    lhs <= rhs
}

pub fn evaluate_snapshot_breaches(
    snapshot: &BreakerMetricsSnapshot,
    thresholds: &BreakerThresholds,
) -> Vec<BreakerCause> {
    let mut breaches = Vec::new();
    let max_reverts = thresholds.max_auto_merge_reverts.max(1);
    let max_ci_transitions = thresholds.max_main_ci_green_to_red.max(1);
    let followup_min_samples = thresholds.followup_fix_min_samples.max(1);
    let max_spot_problems = thresholds.max_spot_check_problems.max(1);
    let max_unjudged = thresholds.max_unjudged_auto_merges.max(1);

    let count_checks: [(&str, u64, u64); 10] = [
        (
            "auto_merge_reverts_in_window",
            snapshot.auto_merge_reverts_in_window,
            snapshot.auto_merge_window_total,
        ),
        (
            "main_ci_green_to_red_transitions",
            snapshot.main_ci_green_to_red_transitions,
            snapshot.auto_merge_window_total,
        ),
        (
            "main_ci_red_count",
            snapshot.main_ci_red_count,
            snapshot.main_ci_window_total,
        ),
        (
            "auto_merge_followup_fixes",
            snapshot.auto_merge_followup_fixes,
            snapshot.auto_merge_followup_window,
        ),
        (
            "small_followup_fixes",
            snapshot.small_followup_fixes,
            snapshot.small_followup_window,
        ),
        (
            "large_followup_fixes",
            snapshot.large_followup_fixes,
            snapshot.large_followup_window,
        ),
        (
            "shadow_small_followup_fixes",
            snapshot.shadow_small_followup_fixes,
            snapshot.shadow_small_followup_window,
        ),
        (
            "shadow_large_followup_fixes",
            snapshot.shadow_large_followup_fixes,
            snapshot.shadow_large_followup_window,
        ),
        (
            "spot_check_problems",
            snapshot.spot_check_problems,
            snapshot.spot_check_window_total,
        ),
        (
            "unjudged_auto_merges",
            snapshot.unjudged_auto_merges,
            snapshot.auto_merge_window_total,
        ),
    ];
    for (field, numerator, denominator) in count_checks {
        if numerator > denominator {
            breaches.push(BreakerCause::InvalidSnapshotCounts {
                field: field.to_string(),
                numerator,
                denominator,
            });
        }
    }

    if snapshot.auto_merge_reverts_in_window >= max_reverts {
        breaches.push(BreakerCause::AutoMergeRevert {
            reverts: snapshot.auto_merge_reverts_in_window,
            window_size: snapshot.auto_merge_window_total,
            threshold: max_reverts,
        });
    }

    if snapshot.main_ci_green_to_red_transitions >= max_ci_transitions {
        breaches.push(BreakerCause::MainCiGreenToRed {
            transitions: snapshot.main_ci_green_to_red_transitions,
            threshold: max_ci_transitions,
        });
    }

    if snapshot.auto_merge_followup_window >= followup_min_samples
        && snapshot.auto_merge_followup_window > 0
    {
        let baseline_bps = thresholds.shadow_followup_fix_baseline_bps.min(BPS_SCALE);
        let max_delta_bps = thresholds.max_followup_fix_delta_bps.min(BPS_SCALE);
        let limit_bps = baseline_bps.saturating_add(max_delta_bps);
        let lhs = u128::from(snapshot.auto_merge_followup_fixes) * u128::from(BPS_SCALE);
        let rhs = u128::from(snapshot.auto_merge_followup_window) * u128::from(limit_bps);
        if lhs > rhs {
            breaches.push(BreakerCause::FollowupFixRateExceeded {
                fixes: snapshot.auto_merge_followup_fixes,
                window_total: snapshot.auto_merge_followup_window,
                baseline_bps,
                max_delta_bps,
            });
        }
    }

    for (stratum, window_total, fixes, cfg) in [
        (
            SizeStratum::Small,
            snapshot.small_followup_window,
            snapshot.small_followup_fixes,
            &thresholds.small_followup,
        ),
        (
            SizeStratum::Large,
            snapshot.large_followup_window,
            snapshot.large_followup_fixes,
            &thresholds.large_followup,
        ),
        (
            SizeStratum::Small,
            snapshot.shadow_small_followup_window,
            snapshot.shadow_small_followup_fixes,
            &thresholds.small_followup,
        ),
        (
            SizeStratum::Large,
            snapshot.shadow_large_followup_window,
            snapshot.shadow_large_followup_fixes,
            &thresholds.large_followup,
        ),
    ] {
        let status = evaluate_stratum_b3(stratum, window_total, fixes, cfg);
        if status.outcome == StratumB3Outcome::Breached
            && let Some(baseline_bps) = status.baseline_bps
        {
            breaches.push(BreakerCause::StratifiedFollowupFixRateExceeded {
                stratum,
                fixes,
                window_total,
                baseline_bps,
                max_delta_bps: status.delta_bps,
            });
        }
    }

    if snapshot.spot_check_problems >= max_spot_problems {
        breaches.push(BreakerCause::SpotCheckProblemRateExceeded {
            problems: snapshot.spot_check_problems,
            window_total: snapshot.spot_check_window_total,
            threshold: max_spot_problems,
        });
    }

    if snapshot.unjudged_auto_merges >= max_unjudged {
        breaches.push(BreakerCause::UnjudgedAutoMerge {
            count: snapshot.unjudged_auto_merges,
            threshold: max_unjudged,
        });
    }

    breaches.sort();
    breaches.dedup();
    breaches
}

fn compute_trip_id(
    tripped_generation: Option<u64>,
    sorted_causes: &[BreakerCause],
    tripped_inputs_sha256: &str,
) -> String {
    let payload = serde_json::to_vec(&(tripped_generation, sorted_causes, tripped_inputs_sha256))
        .unwrap_or_default();
    let digest = sha256_hex(&payload);
    let prefix = digest.get(..16).unwrap_or(&digest);
    format!("trip-{prefix}")
}

fn compute_tripped_inputs_sha256(
    tripping_observations: &[(u64, BreakerMetricsSnapshot)],
    thresholds: &BreakerThresholds,
) -> String {
    let payload = serde_json::to_vec(&(tripping_observations, thresholds)).unwrap_or_default();
    sha256_hex(&payload)
}

pub fn evaluate_breaker(
    events: &[BreakerEvent],
    thresholds: &BreakerThresholds,
    policy_breaker_ack: Option<&str>,
    guards: &BreakerGuards,
) -> BreakerReport {
    let normalized_policy_ack = policy_breaker_ack
        .map(str::trim)
        .filter(|ack| !ack.is_empty());
    let inputs_payload =
        serde_json::to_vec(&(events, thresholds, normalized_policy_ack)).unwrap_or_default();
    let inputs_sha256 = sha256_hex(&inputs_payload);

    let mut state = BreakerState::Closed;
    let mut observed_count = 0u64;
    let mut tripped_generation: Option<u64> = None;
    let mut latest_generation: Option<u64> = None;
    let mut last_valid_ack_generation: Option<u64> = None;
    let mut phase2_entry_ci_ready = false;
    let mut small_stratum_b3 =
        evaluate_stratum_b3(SizeStratum::Small, 0, 0, &thresholds.small_followup);
    let mut large_stratum_b3 =
        evaluate_stratum_b3(SizeStratum::Large, 0, 0, &thresholds.large_followup);
    let mut shadow_small_stratum_b3 =
        evaluate_stratum_b3(SizeStratum::Small, 0, 0, &thresholds.small_followup);
    let mut shadow_large_stratum_b3 =
        evaluate_stratum_b3(SizeStratum::Large, 0, 0, &thresholds.large_followup);
    let mut stratified_b3_ready = false;
    let mut trip_causes: Vec<BreakerCause> = Vec::new();
    let mut active_breaches: Vec<BreakerCause> = Vec::new();
    let mut tripping_observations: Vec<(u64, BreakerMetricsSnapshot)> = Vec::new();
    let mut latest_valid_human_ack: Option<BreakerAck> = None;
    let mut acked_by: Option<BreakerAck> = None;
    let mut closed_by_policy_ack: Option<String> = None;
    let mut rejected_acks: Vec<RejectedAck> = Vec::new();
    let mut consumed_record_refs: BTreeSet<String> = BTreeSet::new();

    for event in events {
        match event {
            BreakerEvent::InputObserved {
                generation,
                metrics_snapshot,
            } => {
                observed_count = observed_count.saturating_add(1);
                let mut breaches = evaluate_snapshot_breaches(metrics_snapshot, thresholds);
                if let Some(prev) = latest_generation
                    && *generation <= prev
                {
                    breaches.push(BreakerCause::NonMonotonicGeneration {
                        previous: prev,
                        observed: *generation,
                    });
                }
                breaches.sort();
                breaches.dedup();

                phase2_entry_ci_ready = evaluate_phase2_ci_readiness(metrics_snapshot, thresholds);
                small_stratum_b3 = evaluate_stratum_b3(
                    SizeStratum::Small,
                    metrics_snapshot.small_followup_window,
                    metrics_snapshot.small_followup_fixes,
                    &thresholds.small_followup,
                );
                large_stratum_b3 = evaluate_stratum_b3(
                    SizeStratum::Large,
                    metrics_snapshot.large_followup_window,
                    metrics_snapshot.large_followup_fixes,
                    &thresholds.large_followup,
                );
                shadow_small_stratum_b3 = evaluate_stratum_b3(
                    SizeStratum::Small,
                    metrics_snapshot.shadow_small_followup_window,
                    metrics_snapshot.shadow_small_followup_fixes,
                    &thresholds.small_followup,
                );
                shadow_large_stratum_b3 = evaluate_stratum_b3(
                    SizeStratum::Large,
                    metrics_snapshot.shadow_large_followup_window,
                    metrics_snapshot.shadow_large_followup_fixes,
                    &thresholds.large_followup,
                );
                stratified_b3_ready = small_stratum_b3.outcome == StratumB3Outcome::Healthy
                    && large_stratum_b3.outcome == StratumB3Outcome::Healthy;

                let effective_gen =
                    latest_generation.map_or(*generation, |prev| prev.max(*generation));
                latest_generation = Some(effective_gen);
                active_breaches = breaches.clone();

                if !breaches.is_empty() {
                    if guards.enforce_guardrail_trip {
                        state = BreakerState::Open;
                        tripped_generation = Some(
                            tripped_generation
                                .map_or(effective_gen, |prev| prev.max(effective_gen)),
                        );
                        tripping_observations.push((*generation, metrics_snapshot.clone()));
                        for cause in &breaches {
                            if !trip_causes.contains(cause) {
                                trip_causes.push(cause.clone());
                            }
                        }
                        trip_causes.sort();
                        latest_valid_human_ack = None;
                        acked_by = None;
                        closed_by_policy_ack = None;
                    }
                } else if state == BreakerState::Open && !guards.require_human_ack_to_close {
                    state = BreakerState::Closed;
                    tripped_generation = None;
                    trip_causes.clear();
                    tripping_observations.clear();
                    latest_valid_human_ack = None;
                    acked_by = None;
                    closed_by_policy_ack = None;
                }
            }
            BreakerEvent::HumanAck(ack) => {
                if state != BreakerState::Open {
                    rejected_acks.push(RejectedAck {
                        ack: ack.clone(),
                        reason: AckRejectionReason::BreakerNotOpen,
                    });
                    continue;
                }

                if guards.require_valid_human_principal {
                    if !ack.principal.is_valid_af_human() {
                        rejected_acks.push(RejectedAck {
                            ack: ack.clone(),
                            reason: AckRejectionReason::NonHumanPrincipal,
                        });
                        continue;
                    }
                    if ack.record_ref.trim().is_empty() {
                        rejected_acks.push(RejectedAck {
                            ack: ack.clone(),
                            reason: AckRejectionReason::BlankRecordRef,
                        });
                        continue;
                    }
                }

                let norm_ref = ack.record_ref.trim().to_string();
                if guards.reject_replayed_record_ref && consumed_record_refs.contains(&norm_ref) {
                    rejected_acks.push(RejectedAck {
                        ack: ack.clone(),
                        reason: AckRejectionReason::ReplayedRecordRef {
                            record_ref: norm_ref,
                        },
                    });
                    continue;
                }

                let min_required_gen = tripped_generation.unwrap_or(0).max(
                    last_valid_ack_generation.map_or(0, |prev_ack| prev_ack.saturating_add(1)),
                );
                if guards.require_fresh_ack_generation {
                    if ack.ack_generation < min_required_gen {
                        rejected_acks.push(RejectedAck {
                            ack: ack.clone(),
                            reason: AckRejectionReason::StaleAckGeneration {
                                ack_generation: ack.ack_generation,
                                required_generation: min_required_gen,
                            },
                        });
                        continue;
                    }
                    if let Some(latest) = latest_generation
                        && ack.ack_generation > latest
                    {
                        rejected_acks.push(RejectedAck {
                            ack: ack.clone(),
                            reason: AckRejectionReason::FutureAckGeneration {
                                ack_generation: ack.ack_generation,
                                latest_generation: latest,
                            },
                        });
                        continue;
                    }
                }

                if guards.require_healthy_inputs_on_close && !active_breaches.is_empty() {
                    rejected_acks.push(RejectedAck {
                        ack: ack.clone(),
                        reason: AckRejectionReason::GuardrailStillBreached,
                    });
                    continue;
                }

                if !norm_ref.is_empty() {
                    consumed_record_refs.insert(norm_ref);
                }
                last_valid_ack_generation = latest_generation.or(Some(ack.ack_generation));
                latest_valid_human_ack = Some(ack.clone());
            }
        }
    }

    if observed_count == 0 && guards.require_observations {
        state = BreakerState::Open;
        tripped_generation = Some(0);
        trip_causes = vec![BreakerCause::NoObservations];
        active_breaches = vec![BreakerCause::NoObservations];
        acked_by = None;
        closed_by_policy_ack = None;
    } else if state == BreakerState::Open && guards.require_human_ack_to_close {
        let trip_inputs_hash = compute_tripped_inputs_sha256(&tripping_observations, thresholds);
        let current_trip_id = compute_trip_id(tripped_generation, &trip_causes, &trip_inputs_hash);
        let healthy_ok = !guards.require_healthy_inputs_on_close || active_breaches.is_empty();
        let policy_matches = normalized_policy_ack == Some(current_trip_id.as_str());
        if healthy_ok && policy_matches {
            state = BreakerState::Closed;
            tripped_generation = None;
            trip_causes.clear();
            tripping_observations.clear();
            acked_by = latest_valid_human_ack;
            closed_by_policy_ack = Some(current_trip_id);
        } else if healthy_ok
            && !guards.require_policy_breaker_ack
            && latest_valid_human_ack.is_some()
        {
            state = BreakerState::Closed;
            tripped_generation = None;
            trip_causes.clear();
            tripping_observations.clear();
            acked_by = latest_valid_human_ack;
            closed_by_policy_ack = normalized_policy_ack.map(ToString::to_string);
        } else if let Some(unmatched_ack) = latest_valid_human_ack {
            rejected_acks.push(RejectedAck {
                ack: unmatched_ack,
                reason: AckRejectionReason::MissingOrMismatchedPolicyAck {
                    expected_trip_id: current_trip_id,
                    policy_breaker_ack: normalized_policy_ack.map(ToString::to_string),
                },
            });
        }
    }

    let trip_id = if state == BreakerState::Open {
        let trip_inputs_hash = if observed_count == 0 {
            inputs_sha256.clone()
        } else {
            compute_tripped_inputs_sha256(&tripping_observations, thresholds)
        };
        Some(compute_trip_id(
            tripped_generation,
            &trip_causes,
            &trip_inputs_hash,
        ))
    } else {
        None
    };

    BreakerReport {
        schema: BREAKER_SCHEMA.to_string(),
        state,
        tripped_generation,
        trip_id,
        latest_generation,
        phase2_entry_ci_ready,
        stratified_b3_ready,
        small_stratum_b3,
        large_stratum_b3,
        shadow_small_stratum_b3,
        shadow_large_stratum_b3,
        causes: trip_causes,
        active_breaches,
        inputs_sha256,
        acked_by,
        closed_by_policy_ack,
        rejected_acks,
    }
}

pub fn apply_breaker_to_eligibility_input(input: &mut EligibilityInput, report: &BreakerReport) {
    input.breaker_inputs_sha256 = Some(report.inputs_sha256.clone());
    input.breaker_trip_id = report.trip_id.clone();
    if report.is_open() {
        input.breaker_open = true;
        input.breaker_causes = report.cause_summaries();
    }
}

pub fn check_breaker_invariants(
    events: &[BreakerEvent],
    thresholds: &BreakerThresholds,
    policy_breaker_ack: Option<&str>,
    report: &BreakerReport,
    eligibility: Option<&EligibilityReport>,
) -> Vec<&'static str> {
    let mut violations = Vec::new();
    let canonical = evaluate_breaker(
        events,
        thresholds,
        policy_breaker_ack,
        &BreakerGuards::default(),
    );

    if (report.state == BreakerState::Open || canonical.state == BreakerState::Open)
        && eligibility.is_some_and(|elig| elig.eligibility == MergeEligibility::Auto)
    {
        violations.push("I7: Auto eligibility granted while circuit breaker is open");
    }

    if canonical.state == BreakerState::Open && report.state == BreakerState::Closed {
        if !canonical.active_breaches.is_empty() {
            violations.push(
                "I7: circuit breaker remained Closed despite active guardrail breach or missing observations",
            );
        } else {
            violations.push(
                "I7: circuit breaker closed without valid base-blob breaker_ack and human ack",
            );
        }
    }

    if let Some(ack) = report.acked_by.as_ref()
        && !ack.is_valid_human_proof()
    {
        violations.push("I7: circuit breaker closed by non-human principal or blank record_ref");
    }

    if report.state == BreakerState::Open
        && (report.tripped_generation.is_none()
            || report.causes.is_empty()
            || report.trip_id.is_none())
    {
        violations.push("I7: open circuit breaker missing tripped_generation, trip_id, or causes");
    }

    violations
}
