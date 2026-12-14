use alloc::collections::BTreeSet;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use serde::{Deserialize, Serialize};

use crate::normalize_provider_key;
use crate::review_policy::{
    ReviewCandidate, ReviewFloor, ReviewQuorumSummary, SlotQuorumReceipt, SlotReviewOutcome,
    evaluate_review_quorum, is_safe_review_account_id, is_safe_review_slot_id,
    is_valid_review_max_rounds,
};
use crate::review_quota::{
    ReviewCandidateAccessState, ReviewCandidateBillingMode, ReviewFallbackTrigger,
    canonical_account_key,
};

pub const DEFAULT_ENTITLEMENT_MAX_AGE_MS: i64 = 5 * 60 * 1_000;

const MAX_OWNER_ID_LEN: usize = 128;
const MAX_RUNTIME_ID_LEN: usize = 64;
const MIN_SHA_LEN: usize = 7;
const MAX_SHA_LEN: usize = 64;

pub fn is_safe_review_provider_token(raw: &str) -> bool {
    let norm = normalize_provider_key(raw);
    let bytes = norm.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_RUNTIME_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn is_safe_review_owner_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_OWNER_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && !trimmed.contains("..")
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
}

pub fn is_safe_review_subject_account_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("default:") {
        return !rest.is_empty() && is_safe_review_account_id(rest);
    }
    is_safe_review_account_id(trimmed)
}

pub fn is_safe_review_runtime_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_RUNTIME_ID_LEN
        && bytes[0].is_ascii_alphanumeric()
        && !trimmed.contains("..")
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

pub fn is_safe_review_sha(raw: &str) -> bool {
    let trimmed = raw.trim();
    let len = trimmed.len();
    (MIN_SHA_LEN..=MAX_SHA_LEN).contains(&len) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEntitlementCheckpoint {
    Queued,
    BeforeExecution,
    BeforeAdoption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEntitlementRevocationReason {
    ImmediateTermination,
    PlanChangedUnsupported,
    PaymentFailed,
    LoggedOut,
    PeriodExpired,
    AccountDeleted,
    Disconnected,
    OwnerChanged,
    TokenRefreshFailed,
    UnauthorizedBillingSwitch,
    EpochSuperseded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEntitlementUnknownReason {
    Unverified,
    MissingPeriodEnd,
    InvalidPeriodEnd,
    StaleVerification,
    ProviderCheckFailed,
    PlanEligibilityUnknown,
    InvalidSubjectIdentifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewPlanEligibility {
    Allowed,
    Unsupported,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewEntitlementStatus {
    Active {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        period_end_ms: Option<i64>,
        #[serde(default)]
        period_end_invalid: bool,
    },
    EndingAtPeriodEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        period_end_ms: Option<i64>,
        #[serde(default)]
        period_end_invalid: bool,
    },
    Revoked {
        reason: ReviewEntitlementRevocationReason,
    },
    Unknown {
        reason: ReviewEntitlementUnknownReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewEntitlementSnapshot {
    pub provider: String,
    pub account_id: String,
    pub owner_id: String,
    pub entitlement_epoch: u64,
    #[serde(default)]
    pub billing_mode: ReviewCandidateBillingMode,
    pub status: ReviewEntitlementStatus,
    #[serde(default)]
    pub plan_eligibility: ReviewPlanEligibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_at_ms: Option<i64>,
    #[serde(default)]
    pub stale: bool,
}

pub struct ReviewEntitlementCheckInput<'a> {
    pub checkpoint: ReviewEntitlementCheckpoint,
    pub expected_owner_id: &'a str,
    pub candidate: &'a ReviewCandidate,
    pub expected_billing_mode: Option<ReviewCandidateBillingMode>,
    pub bound_epoch: Option<u64>,
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewEntitlementVerdict {
    Valid {
        access_state: ReviewCandidateAccessState,
        entitlement_epoch: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        valid_until_ms: Option<i64>,
    },
    Revoked {
        reason: ReviewEntitlementRevocationReason,
    },
    Unknown {
        reason: ReviewEntitlementUnknownReason,
    },
}

impl ReviewEntitlementVerdict {
    pub const fn is_valid(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }

    pub const fn to_access_state(&self) -> ReviewCandidateAccessState {
        match self {
            Self::Valid { access_state, .. } => *access_state,
            Self::Revoked { .. } => ReviewCandidateAccessState::Revoked,
            Self::Unknown { .. } => ReviewCandidateAccessState::Unknown,
        }
    }

    pub const fn to_fallback_trigger(&self) -> Option<ReviewFallbackTrigger> {
        match self {
            Self::Valid { .. } => None,
            Self::Revoked { .. } => Some(ReviewFallbackTrigger::EntitlementLost),
            Self::Unknown { .. } => Some(ReviewFallbackTrigger::UnknownAccess),
        }
    }
}

fn is_entitlement_verification_stale(
    snapshot: &ReviewEntitlementSnapshot,
    now_ms: i64,
    max_verification_age_ms: i64,
) -> bool {
    if snapshot.stale || max_verification_age_ms < 0 {
        return true;
    }
    let Some(observed_ms) = snapshot.observed_at_ms else {
        return true;
    };
    if observed_ms > now_ms {
        return true;
    }
    now_ms.saturating_sub(observed_ms) > max_verification_age_ms
}

pub fn evaluate_review_entitlement(
    input: &ReviewEntitlementCheckInput<'_>,
) -> ReviewEntitlementVerdict {
    if !is_safe_review_owner_id(input.expected_owner_id)
        || !is_safe_review_provider_token(&input.candidate.provider)
        || !is_safe_review_subject_account_id(&input.candidate.account_id)
    {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
        };
    }

    let Some(snap) = input.snapshot else {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::Unverified,
        };
    };

    if !is_safe_review_owner_id(&snap.owner_id)
        || !is_safe_review_provider_token(&snap.provider)
        || !is_safe_review_subject_account_id(&snap.account_id)
    {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
        };
    }

    if canonical_account_key(&snap.provider, &snap.account_id)
        != canonical_account_key(&input.candidate.provider, &input.candidate.account_id)
    {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::Unverified,
        };
    }

    if snap.owner_id.trim() != input.expected_owner_id.trim() {
        return ReviewEntitlementVerdict::Revoked {
            reason: ReviewEntitlementRevocationReason::OwnerChanged,
        };
    }

    if let ReviewEntitlementStatus::Revoked { reason } = snap.status {
        return ReviewEntitlementVerdict::Revoked { reason };
    }

    if snap.billing_mode == ReviewCandidateBillingMode::Unknown
        || input.expected_billing_mode == Some(ReviewCandidateBillingMode::Unknown)
    {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::Unverified,
        };
    }

    if let Some(expected_billing) = input.expected_billing_mode
        && snap.billing_mode != expected_billing
    {
        return ReviewEntitlementVerdict::Revoked {
            reason: ReviewEntitlementRevocationReason::UnauthorizedBillingSwitch,
        };
    }

    if snap.entitlement_epoch == 0 {
        return ReviewEntitlementVerdict::Unknown {
            reason: ReviewEntitlementUnknownReason::Unverified,
        };
    }

    if let Some(bound_epoch) = input.bound_epoch
        && snap.entitlement_epoch != bound_epoch
    {
        return ReviewEntitlementVerdict::Revoked {
            reason: ReviewEntitlementRevocationReason::EpochSuperseded,
        };
    }

    match snap.status {
        ReviewEntitlementStatus::Revoked { reason } => ReviewEntitlementVerdict::Revoked { reason },
        ReviewEntitlementStatus::Unknown { reason } => ReviewEntitlementVerdict::Unknown { reason },
        ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms,
            period_end_invalid,
        } => {
            if period_end_invalid {
                return ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::InvalidPeriodEnd,
                };
            }
            let Some(end_ms) = period_end_ms else {
                return ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::MissingPeriodEnd,
                };
            };
            if input.now_ms >= end_ms {
                return ReviewEntitlementVerdict::Revoked {
                    reason: ReviewEntitlementRevocationReason::PeriodExpired,
                };
            }
            match snap.plan_eligibility {
                ReviewPlanEligibility::Unsupported => {
                    return ReviewEntitlementVerdict::Revoked {
                        reason: ReviewEntitlementRevocationReason::PlanChangedUnsupported,
                    };
                }
                ReviewPlanEligibility::Unknown => {
                    return ReviewEntitlementVerdict::Unknown {
                        reason: ReviewEntitlementUnknownReason::PlanEligibilityUnknown,
                    };
                }
                ReviewPlanEligibility::Allowed => {}
            }
            if is_entitlement_verification_stale(snap, input.now_ms, input.max_verification_age_ms)
            {
                return ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::StaleVerification,
                };
            }
            ReviewEntitlementVerdict::Valid {
                access_state: ReviewCandidateAccessState::EndingAtPeriodEnd,
                entitlement_epoch: snap.entitlement_epoch,
                valid_until_ms: Some(end_ms),
            }
        }
        ReviewEntitlementStatus::Active {
            period_end_ms,
            period_end_invalid,
        } => {
            if period_end_invalid {
                return ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::InvalidPeriodEnd,
                };
            }
            if let Some(end_ms) = period_end_ms
                && input.now_ms >= end_ms
            {
                return ReviewEntitlementVerdict::Revoked {
                    reason: ReviewEntitlementRevocationReason::PeriodExpired,
                };
            }
            match snap.plan_eligibility {
                ReviewPlanEligibility::Unsupported => {
                    return ReviewEntitlementVerdict::Revoked {
                        reason: ReviewEntitlementRevocationReason::PlanChangedUnsupported,
                    };
                }
                ReviewPlanEligibility::Unknown => {
                    return ReviewEntitlementVerdict::Unknown {
                        reason: ReviewEntitlementUnknownReason::PlanEligibilityUnknown,
                    };
                }
                ReviewPlanEligibility::Allowed => {}
            }
            if is_entitlement_verification_stale(snap, input.now_ms, input.max_verification_age_ms)
            {
                return ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::StaleVerification,
                };
            }
            ReviewEntitlementVerdict::Valid {
                access_state: ReviewCandidateAccessState::Active,
                entitlement_epoch: snap.entitlement_epoch,
                valid_until_ms: period_end_ms,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewAttemptInvalidationReason {
    EntitlementRevoked {
        reason: ReviewEntitlementRevocationReason,
    },
    SupersededByNewAttempt,
    TargetShaChanged,
    TargetTreeChanged,
    OwnerChanged,
    RoundAbandoned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewAttemptStatus {
    Queued,
    Running,
    HeldAtExecution {
        reason: ReviewEntitlementUnknownReason,
    },
    HeldAtAdoption {
        reason: ReviewEntitlementUnknownReason,
        pending_outcome: SlotReviewOutcome,
    },
    Invalidated {
        reason: ReviewAttemptInvalidationReason,
        invalidated_at_ms: i64,
    },
    Adopted {
        outcome: SlotReviewOutcome,
        adopted_at_ms: i64,
    },
    Failed {
        outcome: SlotReviewOutcome,
        failed_at_ms: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSlotAttempt {
    pub attempt_id: String,
    pub slot_id: String,
    pub sequence: u64,
    pub owner_id: String,
    pub candidate: ReviewCandidate,
    pub billing_mode: ReviewCandidateBillingMode,
    pub entitlement_epoch: u64,
    pub target_sha: String,
    pub target_tree_hash: String,
    pub status: ReviewAttemptStatus,
    pub last_checkpoint: ReviewEntitlementCheckpoint,
    #[serde(default)]
    pub delivered_receipt_ids: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewLedgerErrorCode {
    InvalidRunId,
    InvalidRoundBounds,
    InvalidOwnerId,
    InvalidTargetSha,
    InvalidTargetTreeHash,
    InvalidRequiredSlots,
    UnknownSlotId,
    InvalidAttemptId,
    DuplicateAttemptId,
    InvalidCandidate,
    CannotOverwriteRequestChanges,
    RoundInvalidated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLedgerError {
    pub code: ReviewLedgerErrorCode,
    pub message: String,
}

impl ReviewLedgerError {
    pub fn new(code: ReviewLedgerErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ReviewLedgerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewAttemptTransition {
    Queued {
        attempt_id: String,
        entitlement_epoch: u64,
    },
    Started {
        attempt_id: String,
    },
    Invalidated {
        attempt_id: String,
        reason: ReviewAttemptInvalidationReason,
    },
    HeldUnknown {
        attempt_id: String,
        reason: ReviewEntitlementUnknownReason,
    },
    RejectedState {
        attempt_id: String,
        reason: ReviewAdoptionRejection,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewAdoptionRejection {
    RoundMismatch,
    AttemptNotFound,
    InvalidDeliveryId,
    DuplicateRedelivery,
    AttemptAlreadyInvalidated {
        reason: ReviewAttemptInvalidationReason,
    },
    AttemptAlreadyFinalized,
    SupersededAttempt,
    AttemptNotRunning,
    TargetShaMismatch,
    TargetTreeMismatch,
    InvalidDeliveryOutcome,
    OutcomeConflictOnRecheck,
    EntitlementRevokedAtAdoption {
        reason: ReviewEntitlementRevocationReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReviewAdoptionDecision {
    Adopted {
        attempt_id: String,
        outcome: SlotReviewOutcome,
    },
    RecordedFailure {
        attempt_id: String,
        outcome: SlotReviewOutcome,
    },
    HeldPendingVerification {
        attempt_id: String,
        reason: ReviewEntitlementUnknownReason,
    },
    Rejected {
        reason: ReviewAdoptionRejection,
    },
}

pub struct QueueSlotAttemptInput<'a> {
    pub slot_id: &'a str,
    pub attempt_id: &'a str,
    pub candidate: &'a ReviewCandidate,
    pub expected_billing_mode: Option<ReviewCandidateBillingMode>,
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

pub struct BeginSlotAttemptInput<'a> {
    pub slot_id: &'a str,
    pub attempt_id: &'a str,
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

pub struct ReviewAttemptDelivery<'a> {
    pub run_id: &'a str,
    pub round_number: u8,
    pub slot_id: &'a str,
    pub attempt_id: &'a str,
    pub delivery_id: &'a str,
    pub delivered_sha: &'a str,
    pub delivered_tree_hash: &'a str,
    pub outcome: SlotReviewOutcome,
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlotRetentionStatus {
    Retained {
        attempt_id: String,
        outcome: SlotReviewOutcome,
    },
    DroppedTargetChanged {
        attempt_id: String,
    },
    DroppedEntitlementRevoked {
        attempt_id: String,
        reason: ReviewEntitlementRevocationReason,
    },
    HeldVerificationUnknown {
        attempt_id: String,
        reason: ReviewEntitlementUnknownReason,
    },
    NotAdopted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        attempt_id: Option<String>,
        outcome: SlotReviewOutcome,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotRetentionEntry {
    pub slot_id: String,
    pub status: SlotRetentionStatus,
}

pub struct RoundRetentionEvalInput<'a> {
    pub current_target_sha: &'a str,
    pub current_target_tree_hash: &'a str,
    pub current_owner_id: &'a str,
    pub floor: ReviewFloor,
    pub min_approvals: u8,
    pub snapshots: &'a [ReviewEntitlementSnapshot],
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundRetentionSummary {
    pub run_id: String,
    pub round_number: u8,
    pub target_matches: bool,
    pub slots: Vec<SlotRetentionEntry>,
    pub quorum: ReviewQuorumSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRoundLedger {
    pub run_id: String,
    pub round_number: u8,
    pub max_rounds: u8,
    pub owner_id: String,
    pub target_sha: String,
    pub target_tree_hash: String,
    pub required_slot_ids: Vec<String>,
    pub attempts: Vec<ReviewSlotAttempt>,
    pub next_sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidated_reason: Option<ReviewAttemptInvalidationReason>,
}

impl ReviewRoundLedger {
    pub fn new(
        run_id: &str,
        round_number: u8,
        max_rounds: u8,
        owner_id: &str,
        target_sha: &str,
        target_tree_hash: &str,
        required_slot_ids: &[&str],
    ) -> Result<Self, ReviewLedgerError> {
        let norm_run_id = run_id.trim();
        if !is_safe_review_runtime_id(norm_run_id) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidRunId,
                "Invalid review run identifier",
            ));
        }
        if !is_valid_review_max_rounds(max_rounds) || round_number < 1 || round_number > max_rounds
        {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidRoundBounds,
                "Round number must be between 1 and max_rounds (1..=3)",
            ));
        }
        let norm_owner_id = owner_id.trim();
        if !is_safe_review_owner_id(norm_owner_id) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidOwnerId,
                "Invalid review owner identifier",
            ));
        }
        let norm_sha = target_sha.trim();
        if !is_safe_review_sha(norm_sha) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidTargetSha,
                "Invalid review target commit SHA",
            ));
        }
        let norm_tree = target_tree_hash.trim();
        if !is_safe_review_sha(norm_tree) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidTargetTreeHash,
                "Invalid review target tree hash",
            ));
        }
        if required_slot_ids.is_empty() {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidRequiredSlots,
                "Review round requires at least one slot",
            ));
        }
        let mut seen = BTreeSet::new();
        let mut slots = Vec::with_capacity(required_slot_ids.len());
        for raw_slot in required_slot_ids {
            let trimmed = raw_slot.trim();
            if !is_safe_review_slot_id(trimmed) || !seen.insert(trimmed.to_string()) {
                return Err(ReviewLedgerError::new(
                    ReviewLedgerErrorCode::InvalidRequiredSlots,
                    "Review round slots must be valid and unique",
                ));
            }
            slots.push(trimmed.to_string());
        }

        Ok(Self {
            run_id: norm_run_id.to_string(),
            round_number,
            max_rounds,
            owner_id: norm_owner_id.to_string(),
            target_sha: norm_sha.to_ascii_lowercase(),
            target_tree_hash: norm_tree.to_ascii_lowercase(),
            required_slot_ids: slots,
            attempts: Vec::new(),
            next_sequence: 1,
            invalidated_reason: None,
        })
    }

    fn supersede_active_slot_attempts(&mut self, slot_id: &str, now_ms: i64) {
        for existing in &mut self.attempts {
            if existing.slot_id == slot_id
                && matches!(
                    existing.status,
                    ReviewAttemptStatus::Queued
                        | ReviewAttemptStatus::Running
                        | ReviewAttemptStatus::HeldAtExecution { .. }
                        | ReviewAttemptStatus::HeldAtAdoption { .. }
                        | ReviewAttemptStatus::Adopted {
                            outcome: SlotReviewOutcome::Approve,
                            ..
                        }
                )
            {
                existing.status = ReviewAttemptStatus::Invalidated {
                    reason: ReviewAttemptInvalidationReason::SupersededByNewAttempt,
                    invalidated_at_ms: now_ms,
                };
            }
        }
    }

    fn latest_slot_attempt_index(&self, slot_id: &str) -> Option<usize> {
        self.attempts
            .iter()
            .enumerate()
            .filter(|(_, a)| a.slot_id == slot_id)
            .max_by_key(|(_, a)| a.sequence)
            .map(|(idx, _)| idx)
    }

    fn find_attempt_index(&self, slot_id: &str, attempt_id: &str) -> Option<usize> {
        self.attempts
            .iter()
            .position(|a| a.slot_id == slot_id && a.attempt_id == attempt_id)
    }

    pub fn queue_slot_attempt(
        &mut self,
        input: &QueueSlotAttemptInput<'_>,
    ) -> Result<ReviewAttemptTransition, ReviewLedgerError> {
        if self.invalidated_reason.is_some() {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::RoundInvalidated,
                "Cannot queue attempt on an invalidated review round",
            ));
        }
        let slot_id = input.slot_id.trim();
        if !self.required_slot_ids.iter().any(|s| s == slot_id) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::UnknownSlotId,
                "Slot is not declared in this review round",
            ));
        }
        let attempt_id = input.attempt_id.trim();
        if !is_safe_review_runtime_id(attempt_id) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidAttemptId,
                "Invalid review attempt identifier",
            ));
        }
        if self.attempts.iter().any(|a| a.attempt_id == attempt_id) {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::DuplicateAttemptId,
                "Duplicate attempt identifier in review round",
            ));
        }

        let norm_provider = normalize_provider_key(&input.candidate.provider);
        let norm_account = input.candidate.account_id.trim();
        if !is_safe_review_provider_token(&norm_provider)
            || !is_safe_review_subject_account_id(norm_account)
        {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::InvalidCandidate,
                "Candidate provider or account identifier is invalid",
            ));
        }

        if let Some(latest_idx) = self.latest_slot_attempt_index(slot_id)
            && matches!(
                self.attempts[latest_idx].status,
                ReviewAttemptStatus::Adopted {
                    outcome: SlotReviewOutcome::RequestChanges,
                    ..
                }
            )
            && self.attempts[latest_idx].target_sha == self.target_sha
            && self.attempts[latest_idx].target_tree_hash == self.target_tree_hash
        {
            return Err(ReviewLedgerError::new(
                ReviewLedgerErrorCode::CannotOverwriteRequestChanges,
                "Cannot queue fallback attempt to clear an adopted request_changes verdict",
            ));
        }

        let norm_candidate = ReviewCandidate {
            provider: norm_provider,
            account_id: norm_account.to_string(),
            model: input
                .candidate
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            effort: input
                .candidate
                .effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
        };

        let verdict = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::Queued,
            expected_owner_id: &self.owner_id,
            candidate: &norm_candidate,
            expected_billing_mode: input.expected_billing_mode,
            bound_epoch: None,
            snapshot: input.snapshot,
            now_ms: input.now_ms,
            max_verification_age_ms: input.max_verification_age_ms,
        });

        let billing_mode = input
            .snapshot
            .map(|s| s.billing_mode)
            .or(input.expected_billing_mode)
            .unwrap_or(ReviewCandidateBillingMode::Unknown);

        match verdict {
            ReviewEntitlementVerdict::Valid {
                entitlement_epoch, ..
            } => {
                self.supersede_active_slot_attempts(slot_id, input.now_ms);
                let seq = self.next_sequence;
                self.next_sequence = self.next_sequence.saturating_add(1);
                self.attempts.push(ReviewSlotAttempt {
                    attempt_id: attempt_id.to_string(),
                    slot_id: slot_id.to_string(),
                    sequence: seq,
                    owner_id: self.owner_id.clone(),
                    candidate: norm_candidate,
                    billing_mode,
                    entitlement_epoch,
                    target_sha: self.target_sha.clone(),
                    target_tree_hash: self.target_tree_hash.clone(),
                    status: ReviewAttemptStatus::Queued,
                    last_checkpoint: ReviewEntitlementCheckpoint::Queued,
                    delivered_receipt_ids: BTreeSet::new(),
                });
                Ok(ReviewAttemptTransition::Queued {
                    attempt_id: attempt_id.to_string(),
                    entitlement_epoch,
                })
            }
            ReviewEntitlementVerdict::Revoked { reason } => {
                self.supersede_active_slot_attempts(slot_id, input.now_ms);
                let seq = self.next_sequence;
                self.next_sequence = self.next_sequence.saturating_add(1);
                let inv_reason = ReviewAttemptInvalidationReason::EntitlementRevoked { reason };
                self.attempts.push(ReviewSlotAttempt {
                    attempt_id: attempt_id.to_string(),
                    slot_id: slot_id.to_string(),
                    sequence: seq,
                    owner_id: self.owner_id.clone(),
                    candidate: norm_candidate,
                    billing_mode,
                    entitlement_epoch: input.snapshot.map(|s| s.entitlement_epoch).unwrap_or(0),
                    target_sha: self.target_sha.clone(),
                    target_tree_hash: self.target_tree_hash.clone(),
                    status: ReviewAttemptStatus::Invalidated {
                        reason: inv_reason,
                        invalidated_at_ms: input.now_ms,
                    },
                    last_checkpoint: ReviewEntitlementCheckpoint::Queued,
                    delivered_receipt_ids: BTreeSet::new(),
                });
                Ok(ReviewAttemptTransition::Invalidated {
                    attempt_id: attempt_id.to_string(),
                    reason: inv_reason,
                })
            }
            ReviewEntitlementVerdict::Unknown { reason } => {
                Ok(ReviewAttemptTransition::HeldUnknown {
                    attempt_id: attempt_id.to_string(),
                    reason,
                })
            }
        }
    }

    pub fn begin_slot_attempt_execution(
        &mut self,
        input: &BeginSlotAttemptInput<'_>,
    ) -> ReviewAttemptTransition {
        let slot_id = input.slot_id.trim();
        let attempt_id = input.attempt_id.trim();
        let Some(idx) = self.find_attempt_index(slot_id, attempt_id) else {
            return ReviewAttemptTransition::RejectedState {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::AttemptNotFound,
            };
        };

        let latest_idx = self.latest_slot_attempt_index(slot_id);
        let current_status = self.attempts[idx].status;
        if let ReviewAttemptStatus::Invalidated { reason, .. } = current_status {
            return ReviewAttemptTransition::RejectedState {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
            };
        }
        if matches!(
            current_status,
            ReviewAttemptStatus::Adopted { .. } | ReviewAttemptStatus::Failed { .. }
        ) {
            return ReviewAttemptTransition::RejectedState {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
            };
        }
        if latest_idx != Some(idx) {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::SupersededByNewAttempt,
                invalidated_at_ms: input.now_ms,
            };
            return ReviewAttemptTransition::RejectedState {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::SupersededAttempt,
            };
        }
        if !matches!(
            current_status,
            ReviewAttemptStatus::Queued | ReviewAttemptStatus::HeldAtExecution { .. }
        ) {
            return ReviewAttemptTransition::RejectedState {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
            };
        }

        if let Some(reason) = self.invalidated_reason {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason,
                invalidated_at_ms: input.now_ms,
            };
            self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeExecution;
            return ReviewAttemptTransition::Invalidated {
                attempt_id: attempt_id.to_string(),
                reason,
            };
        }

        if self.attempts[idx].owner_id.trim() != self.owner_id.trim() {
            let reason = ReviewAttemptInvalidationReason::OwnerChanged;
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason,
                invalidated_at_ms: input.now_ms,
            };
            self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeExecution;
            return ReviewAttemptTransition::Invalidated {
                attempt_id: attempt_id.to_string(),
                reason,
            };
        }

        if self.attempts[idx].target_sha != self.target_sha {
            let reason = ReviewAttemptInvalidationReason::TargetShaChanged;
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason,
                invalidated_at_ms: input.now_ms,
            };
            return ReviewAttemptTransition::Invalidated {
                attempt_id: attempt_id.to_string(),
                reason,
            };
        }
        if self.attempts[idx].target_tree_hash != self.target_tree_hash {
            let reason = ReviewAttemptInvalidationReason::TargetTreeChanged;
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason,
                invalidated_at_ms: input.now_ms,
            };
            return ReviewAttemptTransition::Invalidated {
                attempt_id: attempt_id.to_string(),
                reason,
            };
        }

        let verdict = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
            expected_owner_id: &self.owner_id,
            candidate: &self.attempts[idx].candidate,
            expected_billing_mode: Some(self.attempts[idx].billing_mode),
            bound_epoch: Some(self.attempts[idx].entitlement_epoch),
            snapshot: input.snapshot,
            now_ms: input.now_ms,
            max_verification_age_ms: input.max_verification_age_ms,
        });

        match verdict {
            ReviewEntitlementVerdict::Valid { .. } => {
                self.attempts[idx].status = ReviewAttemptStatus::Running;
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeExecution;
                ReviewAttemptTransition::Started {
                    attempt_id: attempt_id.to_string(),
                }
            }
            ReviewEntitlementVerdict::Revoked { reason } => {
                let inv_reason = ReviewAttemptInvalidationReason::EntitlementRevoked { reason };
                self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                    reason: inv_reason,
                    invalidated_at_ms: input.now_ms,
                };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeExecution;
                ReviewAttemptTransition::Invalidated {
                    attempt_id: attempt_id.to_string(),
                    reason: inv_reason,
                }
            }
            ReviewEntitlementVerdict::Unknown { reason } => {
                self.attempts[idx].status = ReviewAttemptStatus::HeldAtExecution { reason };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeExecution;
                ReviewAttemptTransition::HeldUnknown {
                    attempt_id: attempt_id.to_string(),
                    reason,
                }
            }
        }
    }

    pub fn invalidate_slot_attempt(
        &mut self,
        slot_id: &str,
        attempt_id: &str,
        reason: ReviewAttemptInvalidationReason,
        now_ms: i64,
    ) -> bool {
        let Some(idx) = self.find_attempt_index(slot_id.trim(), attempt_id.trim()) else {
            return false;
        };
        if matches!(
            self.attempts[idx].status,
            ReviewAttemptStatus::Invalidated { .. }
                | ReviewAttemptStatus::Adopted {
                    outcome: SlotReviewOutcome::RequestChanges,
                    ..
                }
        ) {
            return false;
        }
        self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
            reason,
            invalidated_at_ms: now_ms,
        };
        true
    }

    pub fn invalidate_subject_attempts(
        &mut self,
        provider: &str,
        account_id: &str,
        reason: ReviewEntitlementRevocationReason,
        now_ms: i64,
    ) -> usize {
        let target_key = canonical_account_key(provider, account_id);
        let inv_reason = ReviewAttemptInvalidationReason::EntitlementRevoked { reason };
        let mut count = 0usize;
        for attempt in &mut self.attempts {
            if canonical_account_key(&attempt.candidate.provider, &attempt.candidate.account_id)
                != target_key
            {
                continue;
            }
            if matches!(
                attempt.status,
                ReviewAttemptStatus::Queued
                    | ReviewAttemptStatus::Running
                    | ReviewAttemptStatus::HeldAtExecution { .. }
                    | ReviewAttemptStatus::HeldAtAdoption { .. }
                    | ReviewAttemptStatus::Adopted {
                        outcome: SlotReviewOutcome::Approve,
                        ..
                    }
            ) {
                attempt.status = ReviewAttemptStatus::Invalidated {
                    reason: inv_reason,
                    invalidated_at_ms: now_ms,
                };
                count += 1;
            }
        }
        count
    }

    pub fn invalidate_for_target_change(
        &mut self,
        new_sha: &str,
        new_tree_hash: &str,
        now_ms: i64,
    ) -> usize {
        let sha_changed = !new_sha.trim().eq_ignore_ascii_case(&self.target_sha);
        let tree_changed = !new_tree_hash
            .trim()
            .eq_ignore_ascii_case(&self.target_tree_hash);
        if !sha_changed && !tree_changed {
            return 0;
        }
        let reason = if sha_changed {
            ReviewAttemptInvalidationReason::TargetShaChanged
        } else {
            ReviewAttemptInvalidationReason::TargetTreeChanged
        };
        self.invalidated_reason = Some(reason);
        let mut count = 0usize;
        for attempt in &mut self.attempts {
            if !matches!(attempt.status, ReviewAttemptStatus::Invalidated { .. }) {
                attempt.status = ReviewAttemptStatus::Invalidated {
                    reason,
                    invalidated_at_ms: now_ms,
                };
                count += 1;
            }
        }
        count
    }

    pub fn adopt_slot_attempt_result(
        &mut self,
        delivery: &ReviewAttemptDelivery<'_>,
    ) -> ReviewAdoptionDecision {
        if delivery.run_id.trim() != self.run_id || delivery.round_number != self.round_number {
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::RoundMismatch,
            };
        }

        let delivery_id = delivery.delivery_id.trim();
        if !is_safe_review_runtime_id(delivery_id) {
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::InvalidDeliveryId,
            };
        }

        let slot_id = delivery.slot_id.trim();
        let attempt_id = delivery.attempt_id.trim();
        let Some(idx) = self.find_attempt_index(slot_id, attempt_id) else {
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::AttemptNotFound,
            };
        };

        if self.attempts[idx]
            .delivered_receipt_ids
            .contains(delivery_id)
        {
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::DuplicateRedelivery,
            };
        }

        match self.attempts[idx].status {
            ReviewAttemptStatus::Invalidated { reason, .. } => {
                self.attempts[idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
                };
            }
            ReviewAttemptStatus::Adopted { .. } | ReviewAttemptStatus::Failed { .. } => {
                self.attempts[idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
                };
            }
            _ => {}
        }

        if self.latest_slot_attempt_index(slot_id) != Some(idx) {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::SupersededByNewAttempt,
                invalidated_at_ms: delivery.now_ms,
            };
            self.attempts[idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::SupersededAttempt,
            };
        }

        match self.attempts[idx].status {
            ReviewAttemptStatus::Running => {}
            ReviewAttemptStatus::HeldAtAdoption {
                pending_outcome, ..
            } => {
                if pending_outcome != delivery.outcome {
                    return ReviewAdoptionDecision::Rejected {
                        reason: ReviewAdoptionRejection::OutcomeConflictOnRecheck,
                    };
                }
            }
            ReviewAttemptStatus::Queued | ReviewAttemptStatus::HeldAtExecution { .. } => {
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::AttemptNotRunning,
                };
            }
            ReviewAttemptStatus::Invalidated { reason, .. } => {
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
                };
            }
            ReviewAttemptStatus::Adopted { .. } | ReviewAttemptStatus::Failed { .. } => {
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
                };
            }
        }

        if !delivery
            .delivered_sha
            .trim()
            .eq_ignore_ascii_case(&self.target_sha)
            || !self.attempts[idx]
                .target_sha
                .eq_ignore_ascii_case(&self.target_sha)
        {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::TargetShaChanged,
                invalidated_at_ms: delivery.now_ms,
            };
            self.attempts[idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::TargetShaMismatch,
            };
        }

        if !delivery
            .delivered_tree_hash
            .trim()
            .eq_ignore_ascii_case(&self.target_tree_hash)
            || !self.attempts[idx]
                .target_tree_hash
                .eq_ignore_ascii_case(&self.target_tree_hash)
        {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::TargetTreeChanged,
                invalidated_at_ms: delivery.now_ms,
            };
            self.attempts[idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::TargetTreeMismatch,
            };
        }

        match delivery.outcome {
            SlotReviewOutcome::Pending
            | SlotReviewOutcome::Running
            | SlotReviewOutcome::Invalidated => {
                return ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::InvalidDeliveryOutcome,
                };
            }
            SlotReviewOutcome::Failed | SlotReviewOutcome::Unavailable => {
                self.attempts[idx].status = ReviewAttemptStatus::Failed {
                    outcome: delivery.outcome,
                    failed_at_ms: delivery.now_ms,
                };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
                self.attempts[idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                return ReviewAdoptionDecision::RecordedFailure {
                    attempt_id: attempt_id.to_string(),
                    outcome: delivery.outcome,
                };
            }
            SlotReviewOutcome::Approve | SlotReviewOutcome::RequestChanges => {}
        }

        if let Some(reason) = self.invalidated_reason {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason,
                invalidated_at_ms: delivery.now_ms,
            };
            self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
            self.attempts[idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
            };
        }

        if self.attempts[idx].owner_id.trim() != self.owner_id.trim() {
            self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::OwnerChanged,
                invalidated_at_ms: delivery.now_ms,
            };
            self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
            self.attempts[idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                    reason: ReviewEntitlementRevocationReason::OwnerChanged,
                },
            };
        }

        let verdict = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
            expected_owner_id: &self.owner_id,
            candidate: &self.attempts[idx].candidate,
            expected_billing_mode: Some(self.attempts[idx].billing_mode),
            bound_epoch: Some(self.attempts[idx].entitlement_epoch),
            snapshot: delivery.snapshot,
            now_ms: delivery.now_ms,
            max_verification_age_ms: delivery.max_verification_age_ms,
        });

        match verdict {
            ReviewEntitlementVerdict::Valid { .. } => {
                self.attempts[idx].status = ReviewAttemptStatus::Adopted {
                    outcome: delivery.outcome,
                    adopted_at_ms: delivery.now_ms,
                };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
                self.attempts[idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                ReviewAdoptionDecision::Adopted {
                    attempt_id: attempt_id.to_string(),
                    outcome: delivery.outcome,
                }
            }
            ReviewEntitlementVerdict::Revoked { reason } => {
                self.attempts[idx].status = ReviewAttemptStatus::Invalidated {
                    reason: ReviewAttemptInvalidationReason::EntitlementRevoked { reason },
                    invalidated_at_ms: delivery.now_ms,
                };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
                self.attempts[idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                ReviewAdoptionDecision::Rejected {
                    reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption { reason },
                }
            }
            ReviewEntitlementVerdict::Unknown { reason } => {
                self.attempts[idx].status = ReviewAttemptStatus::HeldAtAdoption {
                    reason,
                    pending_outcome: delivery.outcome,
                };
                self.attempts[idx].last_checkpoint = ReviewEntitlementCheckpoint::BeforeAdoption;
                ReviewAdoptionDecision::HeldPendingVerification {
                    attempt_id: attempt_id.to_string(),
                    reason,
                }
            }
        }
    }

    pub fn evaluate_round_retention_and_quorum(
        &self,
        input: &RoundRetentionEvalInput<'_>,
    ) -> RoundRetentionSummary {
        let current_sha = input.current_target_sha.trim();
        let current_tree = input.current_target_tree_hash.trim();
        let target_matches = self.invalidated_reason.is_none()
            && current_sha.eq_ignore_ascii_case(&self.target_sha)
            && current_tree.eq_ignore_ascii_case(&self.target_tree_hash);

        let mut slot_entries = Vec::with_capacity(self.required_slot_ids.len());
        let mut receipts = Vec::with_capacity(self.required_slot_ids.len());

        for slot_id in &self.required_slot_ids {
            let Some(latest_idx) = self.latest_slot_attempt_index(slot_id) else {
                slot_entries.push(SlotRetentionEntry {
                    slot_id: slot_id.clone(),
                    status: SlotRetentionStatus::NotAdopted {
                        attempt_id: None,
                        outcome: SlotReviewOutcome::Pending,
                    },
                });
                receipts.push(SlotQuorumReceipt {
                    slot_id: slot_id.clone(),
                    provider: String::new(),
                    outcome: SlotReviewOutcome::Pending,
                    current_head: target_matches,
                    valid_entitlement: false,
                });
                continue;
            };

            let attempt = &self.attempts[latest_idx];
            match attempt.status {
                ReviewAttemptStatus::Adopted { outcome, .. } => {
                    let attempt_matches_target = target_matches
                        && attempt.target_sha.eq_ignore_ascii_case(current_sha)
                        && attempt.target_tree_hash.eq_ignore_ascii_case(current_tree);

                    if !attempt_matches_target {
                        slot_entries.push(SlotRetentionEntry {
                            slot_id: slot_id.clone(),
                            status: SlotRetentionStatus::DroppedTargetChanged {
                                attempt_id: attempt.attempt_id.clone(),
                            },
                        });
                        receipts.push(SlotQuorumReceipt {
                            slot_id: slot_id.clone(),
                            provider: attempt.candidate.provider.clone(),
                            outcome,
                            current_head: false,
                            valid_entitlement: false,
                        });
                        continue;
                    }

                    if !is_safe_review_owner_id(input.current_owner_id) {
                        slot_entries.push(SlotRetentionEntry {
                            slot_id: slot_id.clone(),
                            status: SlotRetentionStatus::HeldVerificationUnknown {
                                attempt_id: attempt.attempt_id.clone(),
                                reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
                            },
                        });
                        receipts.push(SlotQuorumReceipt {
                            slot_id: slot_id.clone(),
                            provider: attempt.candidate.provider.clone(),
                            outcome,
                            current_head: true,
                            valid_entitlement: false,
                        });
                        continue;
                    }

                    if input.current_owner_id.trim() != self.owner_id.trim()
                        || input.current_owner_id.trim() != attempt.owner_id.trim()
                    {
                        slot_entries.push(SlotRetentionEntry {
                            slot_id: slot_id.clone(),
                            status: SlotRetentionStatus::DroppedEntitlementRevoked {
                                attempt_id: attempt.attempt_id.clone(),
                                reason: ReviewEntitlementRevocationReason::OwnerChanged,
                            },
                        });
                        receipts.push(SlotQuorumReceipt {
                            slot_id: slot_id.clone(),
                            provider: attempt.candidate.provider.clone(),
                            outcome,
                            current_head: true,
                            valid_entitlement: false,
                        });
                        continue;
                    }

                    let target_acct_key = canonical_account_key(
                        &attempt.candidate.provider,
                        &attempt.candidate.account_id,
                    );
                    let mut matched_count = 0usize;
                    let mut first_revoked: Option<ReviewEntitlementRevocationReason> = None;
                    let mut first_unknown: Option<ReviewEntitlementUnknownReason> = None;
                    let mut consistent_valid: Option<(
                        ReviewCandidateAccessState,
                        u64,
                        Option<i64>,
                    )> = None;
                    let mut conflicting_valid = false;

                    for snap in input.snapshots {
                        if canonical_account_key(&snap.provider, &snap.account_id)
                            != target_acct_key
                        {
                            continue;
                        }
                        matched_count += 1;
                        let snap_verdict =
                            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                                checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
                                expected_owner_id: input.current_owner_id,
                                candidate: &attempt.candidate,
                                expected_billing_mode: Some(attempt.billing_mode),
                                bound_epoch: Some(attempt.entitlement_epoch),
                                snapshot: Some(snap),
                                now_ms: input.now_ms,
                                max_verification_age_ms: input.max_verification_age_ms,
                            });
                        match snap_verdict {
                            ReviewEntitlementVerdict::Revoked { reason } => {
                                if first_revoked.is_none() {
                                    first_revoked = Some(reason);
                                }
                            }
                            ReviewEntitlementVerdict::Unknown { reason } => {
                                if first_unknown.is_none() {
                                    first_unknown = Some(reason);
                                }
                            }
                            ReviewEntitlementVerdict::Valid {
                                access_state,
                                entitlement_epoch,
                                valid_until_ms,
                            } => {
                                let sig = (access_state, entitlement_epoch, valid_until_ms);
                                if let Some(prev) = consistent_valid {
                                    if prev != sig {
                                        conflicting_valid = true;
                                    }
                                } else {
                                    consistent_valid = Some(sig);
                                }
                            }
                        }
                    }

                    let verdict = if matched_count == 0 {
                        ReviewEntitlementVerdict::Unknown {
                            reason: ReviewEntitlementUnknownReason::Unverified,
                        }
                    } else if let Some(reason) = first_revoked {
                        ReviewEntitlementVerdict::Revoked { reason }
                    } else if let Some(reason) = first_unknown {
                        ReviewEntitlementVerdict::Unknown { reason }
                    } else if conflicting_valid {
                        ReviewEntitlementVerdict::Unknown {
                            reason: ReviewEntitlementUnknownReason::Unverified,
                        }
                    } else if let Some((access_state, entitlement_epoch, valid_until_ms)) =
                        consistent_valid
                    {
                        ReviewEntitlementVerdict::Valid {
                            access_state,
                            entitlement_epoch,
                            valid_until_ms,
                        }
                    } else {
                        ReviewEntitlementVerdict::Unknown {
                            reason: ReviewEntitlementUnknownReason::Unverified,
                        }
                    };

                    match verdict {
                        ReviewEntitlementVerdict::Valid { .. } => {
                            slot_entries.push(SlotRetentionEntry {
                                slot_id: slot_id.clone(),
                                status: SlotRetentionStatus::Retained {
                                    attempt_id: attempt.attempt_id.clone(),
                                    outcome,
                                },
                            });
                            receipts.push(SlotQuorumReceipt {
                                slot_id: slot_id.clone(),
                                provider: attempt.candidate.provider.clone(),
                                outcome,
                                current_head: true,
                                valid_entitlement: true,
                            });
                        }
                        ReviewEntitlementVerdict::Revoked { reason } => {
                            slot_entries.push(SlotRetentionEntry {
                                slot_id: slot_id.clone(),
                                status: SlotRetentionStatus::DroppedEntitlementRevoked {
                                    attempt_id: attempt.attempt_id.clone(),
                                    reason,
                                },
                            });
                            receipts.push(SlotQuorumReceipt {
                                slot_id: slot_id.clone(),
                                provider: attempt.candidate.provider.clone(),
                                outcome,
                                current_head: true,
                                valid_entitlement: false,
                            });
                        }
                        ReviewEntitlementVerdict::Unknown { reason } => {
                            slot_entries.push(SlotRetentionEntry {
                                slot_id: slot_id.clone(),
                                status: SlotRetentionStatus::HeldVerificationUnknown {
                                    attempt_id: attempt.attempt_id.clone(),
                                    reason,
                                },
                            });
                            receipts.push(SlotQuorumReceipt {
                                slot_id: slot_id.clone(),
                                provider: attempt.candidate.provider.clone(),
                                outcome,
                                current_head: true,
                                valid_entitlement: false,
                            });
                        }
                    }
                }
                ReviewAttemptStatus::Queued | ReviewAttemptStatus::HeldAtExecution { .. } => {
                    slot_entries.push(SlotRetentionEntry {
                        slot_id: slot_id.clone(),
                        status: SlotRetentionStatus::NotAdopted {
                            attempt_id: Some(attempt.attempt_id.clone()),
                            outcome: SlotReviewOutcome::Pending,
                        },
                    });
                    receipts.push(SlotQuorumReceipt {
                        slot_id: slot_id.clone(),
                        provider: attempt.candidate.provider.clone(),
                        outcome: SlotReviewOutcome::Pending,
                        current_head: target_matches,
                        valid_entitlement: false,
                    });
                }
                ReviewAttemptStatus::Running | ReviewAttemptStatus::HeldAtAdoption { .. } => {
                    slot_entries.push(SlotRetentionEntry {
                        slot_id: slot_id.clone(),
                        status: SlotRetentionStatus::NotAdopted {
                            attempt_id: Some(attempt.attempt_id.clone()),
                            outcome: SlotReviewOutcome::Running,
                        },
                    });
                    receipts.push(SlotQuorumReceipt {
                        slot_id: slot_id.clone(),
                        provider: attempt.candidate.provider.clone(),
                        outcome: SlotReviewOutcome::Running,
                        current_head: target_matches,
                        valid_entitlement: false,
                    });
                }
                ReviewAttemptStatus::Failed { outcome, .. } => {
                    slot_entries.push(SlotRetentionEntry {
                        slot_id: slot_id.clone(),
                        status: SlotRetentionStatus::NotAdopted {
                            attempt_id: Some(attempt.attempt_id.clone()),
                            outcome,
                        },
                    });
                    receipts.push(SlotQuorumReceipt {
                        slot_id: slot_id.clone(),
                        provider: attempt.candidate.provider.clone(),
                        outcome,
                        current_head: target_matches,
                        valid_entitlement: false,
                    });
                }
                ReviewAttemptStatus::Invalidated { .. } => {
                    slot_entries.push(SlotRetentionEntry {
                        slot_id: slot_id.clone(),
                        status: SlotRetentionStatus::NotAdopted {
                            attempt_id: Some(attempt.attempt_id.clone()),
                            outcome: SlotReviewOutcome::Invalidated,
                        },
                    });
                    receipts.push(SlotQuorumReceipt {
                        slot_id: slot_id.clone(),
                        provider: attempt.candidate.provider.clone(),
                        outcome: SlotReviewOutcome::Invalidated,
                        current_head: target_matches,
                        valid_entitlement: false,
                    });
                }
            }
        }

        let expected_refs: Vec<&str> = self.required_slot_ids.iter().map(String::as_str).collect();
        let quorum =
            evaluate_review_quorum(input.floor, input.min_approvals, &expected_refs, &receipts);

        RoundRetentionSummary {
            run_id: self.run_id.clone(),
            round_number: self.round_number,
            target_matches,
            slots: slot_entries,
            quorum,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_765_000_000_000;
    const SHA_1: &str = "1111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const TREE_1: &str = "2222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const SHA_2: &str = "3333333ccccccccccccccccccccccccccccccccc";
    const TREE_2: &str = "4444444ddddddddddddddddddddddddddddddddd";

    fn cand(provider: &str, account_id: &str, model: &str) -> ReviewCandidate {
        ReviewCandidate {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            model: Some(model.to_string()),
            effort: Some("high".to_string()),
        }
    }

    fn active_snap(
        provider: &str,
        account_id: &str,
        owner_id: &str,
        epoch: u64,
        observed_at_ms: i64,
    ) -> ReviewEntitlementSnapshot {
        ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: owner_id.to_string(),
            entitlement_epoch: epoch,
            billing_mode: ReviewCandidateBillingMode::Subscription,
            status: ReviewEntitlementStatus::Active {
                period_end_ms: None,
                period_end_invalid: false,
            },
            plan_eligibility: ReviewPlanEligibility::Allowed,
            observed_at_ms: Some(observed_at_ms),
            stale: false,
        }
    }

    #[test]
    fn ending_at_period_end_vs_immediate_termination_and_1ms_validity_window() {
        let candidate = cand("claude", "acc-c1", "claude-opus-5-5");
        let end_ms = T0 + 10_000;

        let mut ending = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 1_000);
        ending.status = ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms: Some(end_ms),
            period_end_invalid: false,
        };

        let before_end = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
            expected_owner_id: "owner-1",
            candidate: &candidate,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            bound_epoch: Some(1),
            snapshot: Some(&ending),
            now_ms: end_ms - 1,
            max_verification_age_ms: 60_000,
        });
        assert_eq!(
            before_end,
            ReviewEntitlementVerdict::Valid {
                access_state: ReviewCandidateAccessState::EndingAtPeriodEnd,
                entitlement_epoch: 1,
                valid_until_ms: Some(end_ms),
            }
        );

        let at_exact_end = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
            expected_owner_id: "owner-1",
            candidate: &candidate,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            bound_epoch: Some(1),
            snapshot: Some(&ending),
            now_ms: end_ms,
            max_verification_age_ms: 60_000,
        });
        assert_eq!(
            at_exact_end,
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::PeriodExpired,
            }
        );
        assert_eq!(
            at_exact_end.to_fallback_trigger(),
            Some(ReviewFallbackTrigger::EntitlementLost)
        );

        let mut ending_missing_date = ending.clone();
        ending_missing_date.status = ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms: None,
            period_end_invalid: false,
        };
        let missing_res = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::Queued,
            expected_owner_id: "owner-1",
            candidate: &candidate,
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            bound_epoch: None,
            snapshot: Some(&ending_missing_date),
            now_ms: T0,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            missing_res,
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::MissingPeriodEnd,
            }
        );
        assert!(!missing_res.is_valid());

        let mut ending_invalid_date = ending.clone();
        ending_invalid_date.status = ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms: Some(end_ms),
            period_end_invalid: true,
        };
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: None,
                snapshot: Some(&ending_invalid_date),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::InvalidPeriodEnd,
            }
        );

        let mut immediate = ending;
        immediate.status = ReviewEntitlementStatus::Revoked {
            reason: ReviewEntitlementRevocationReason::ImmediateTermination,
        };
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(1),
                snapshot: Some(&immediate),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::ImmediateTermination,
            }
        );
    }

    #[test]
    fn all_revocation_lifecycle_events_and_unknown_verification_fail_closed() {
        let candidate = cand("codex", "acc-x1", "gpt-6-3-astra");

        let revocation_cases = [
            ReviewEntitlementRevocationReason::ImmediateTermination,
            ReviewEntitlementRevocationReason::PlanChangedUnsupported,
            ReviewEntitlementRevocationReason::PaymentFailed,
            ReviewEntitlementRevocationReason::LoggedOut,
            ReviewEntitlementRevocationReason::PeriodExpired,
            ReviewEntitlementRevocationReason::AccountDeleted,
            ReviewEntitlementRevocationReason::Disconnected,
            ReviewEntitlementRevocationReason::TokenRefreshFailed,
        ];

        for reason in revocation_cases {
            let mut snap = active_snap("codex", "acc-x1", "owner-1", 3, T0 - 500);
            snap.status = ReviewEntitlementStatus::Revoked { reason };
            let verdict = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(3),
                snapshot: Some(&snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
            assert_eq!(verdict, ReviewEntitlementVerdict::Revoked { reason });
            assert_eq!(
                verdict.to_access_state(),
                ReviewCandidateAccessState::Revoked
            );
        }

        let owner_changed_snap = active_snap("codex", "acc-x1", "owner-2", 3, T0 - 500);
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(3),
                snapshot: Some(&owner_changed_snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::OwnerChanged,
            }
        );

        let mut plan_downgraded = active_snap("codex", "acc-x1", "owner-1", 3, T0 - 500);
        plan_downgraded.plan_eligibility = ReviewPlanEligibility::Unsupported;
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: None,
                snapshot: Some(&plan_downgraded),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::PlanChangedUnsupported,
            }
        );

        let mut paid_switch = active_snap("codex", "acc-x1", "owner-1", 3, T0 - 500);
        paid_switch.billing_mode = ReviewCandidateBillingMode::PaidApi;
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(3),
                snapshot: Some(&paid_switch),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::UnauthorizedBillingSwitch,
            }
        );

        let resubscribed_snap = active_snap("codex", "acc-x1", "owner-1", 4, T0 - 500);
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(3),
                snapshot: Some(&resubscribed_snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Revoked {
                reason: ReviewEntitlementRevocationReason::EpochSuperseded,
            }
        );
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: None,
                snapshot: Some(&resubscribed_snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Valid {
                access_state: ReviewCandidateAccessState::Active,
                entitlement_epoch: 4,
                valid_until_ms: None,
            }
        );

        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: None,
                snapshot: None,
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::Unverified,
            }
        );

        let stale_snap = active_snap(
            "codex",
            "acc-x1",
            "owner-1",
            4,
            T0 - DEFAULT_ENTITLEMENT_MAX_AGE_MS - 1,
        );
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeAdoption,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(4),
                snapshot: Some(&stale_snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::StaleVerification,
            }
        );

        let mut plan_unknown = active_snap("codex", "acc-x1", "owner-1", 4, T0 - 1_000);
        plan_unknown.plan_eligibility = ReviewPlanEligibility::Unknown;
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::BeforeExecution,
                expected_owner_id: "owner-1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                bound_epoch: Some(4),
                snapshot: Some(&plan_unknown),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::PlanEligibilityUnknown,
            }
        );
    }

    #[test]
    fn invalidated_attempt_rejects_late_approval_even_after_reauth_and_restart_redelivery() {
        let mut ledger =
            ReviewRoundLedger::new("run-1", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round ledger");
        let candidate = cand("claude", "acc-c1", "claude-opus-5-5");
        let snap_ep1 = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 1_000);

        assert_eq!(
            ledger
                .queue_slot_attempt(&QueueSlotAttemptInput {
                    slot_id: "slot-a",
                    attempt_id: "att-1",
                    candidate: &candidate,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_ep1),
                    now_ms: T0,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue"),
            ReviewAttemptTransition::Queued {
                attempt_id: "att-1".to_string(),
                entitlement_epoch: 1,
            }
        );

        assert_eq!(
            ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-1",
                snapshot: Some(&snap_ep1),
                now_ms: T0 + 100,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAttemptTransition::Started {
                attempt_id: "att-1".to_string(),
            }
        );

        let invalidated_count = ledger.invalidate_subject_attempts(
            "claude",
            "acc-c1",
            ReviewEntitlementRevocationReason::LoggedOut,
            T0 + 200,
        );
        assert_eq!(invalidated_count, 1);

        let snap_ep2_reauthed = active_snap("claude", "acc-c1", "owner-1", 2, T0 + 300);

        let late_approval = ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
            run_id: "run-1",
            round_number: 1,
            slot_id: "slot-a",
            attempt_id: "att-1",
            delivery_id: "del-late-1",
            delivered_sha: SHA_1,
            delivered_tree_hash: TREE_1,
            outcome: SlotReviewOutcome::Approve,
            snapshot: Some(&snap_ep2_reauthed),
            now_ms: T0 + 400,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            late_approval,
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated {
                    reason: ReviewAttemptInvalidationReason::EntitlementRevoked {
                        reason: ReviewEntitlementRevocationReason::LoggedOut,
                    },
                },
            }
        );

        let mut reloaded = ledger.clone();

        assert_eq!(
            reloaded.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-late-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2_reauthed),
                now_ms: T0 + 500,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::DuplicateRedelivery,
            }
        );

        assert_eq!(
            reloaded.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-late-2",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2_reauthed),
                now_ms: T0 + 600,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated {
                    reason: ReviewAttemptInvalidationReason::EntitlementRevoked {
                        reason: ReviewEntitlementRevocationReason::LoggedOut,
                    },
                },
            }
        );

        assert_eq!(
            reloaded
                .queue_slot_attempt(&QueueSlotAttemptInput {
                    slot_id: "slot-a",
                    attempt_id: "att-2",
                    candidate: &candidate,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_ep2_reauthed),
                    now_ms: T0 + 700,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue new attempt after reauth"),
            ReviewAttemptTransition::Queued {
                attempt_id: "att-2".to_string(),
                entitlement_epoch: 2,
            }
        );
        assert_eq!(
            reloaded.begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-2",
                snapshot: Some(&snap_ep2_reauthed),
                now_ms: T0 + 800,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAttemptTransition::Started {
                attempt_id: "att-2".to_string(),
            }
        );
        assert_eq!(
            reloaded.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-1",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-2",
                delivery_id: "del-new-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_ep2_reauthed),
                now_ms: T0 + 900,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-2".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let eval = reloaded.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            snapshots: core::slice::from_ref(&snap_ep2_reauthed),
            now_ms: T0 + 1_000,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert!(eval.quorum.approved);
        assert_eq!(eval.quorum.distinct_approved_providers, 1);
    }

    #[test]
    fn parallel_slot_retention_requires_same_sha_and_valid_subject_and_blocks_unknown() {
        let mut ledger = ReviewRoundLedger::new(
            "run-2",
            1,
            3,
            "owner-1",
            SHA_1,
            TREE_1,
            &["slot-a", "slot-b"],
        )
        .expect("round");
        let cand_a = cand("claude", "acc-c1", "claude-opus-5-5");
        let cand_b = cand("codex", "acc-x1", "gpt-6-3-astra");
        let cand_b_backup = cand("agy", "acc-g1", "gemini-4-neon");

        let snap_a = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 1_000);
        let snap_b = active_snap("codex", "acc-x1", "owner-1", 1, T0 - 1_000);
        let snap_g = active_snap("agy", "acc-g1", "owner-1", 1, T0 - 1_000);

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue a");
        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-b",
                attempt_id: "b-1",
                candidate: &cand_b,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue b");

        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "a-1",
            snapshot: Some(&snap_a),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "b-1",
            snapshot: Some(&snap_b),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });

        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-2",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "a-1",
                delivery_id: "del-a-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_a),
                now_ms: T0 + 100,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "a-1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let mut snap_b_failed = snap_b.clone();
        snap_b_failed.status = ReviewEntitlementStatus::Revoked {
            reason: ReviewEntitlementRevocationReason::PaymentFailed,
        };
        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-2",
                round_number: 1,
                slot_id: "slot-b",
                attempt_id: "b-1",
                delivery_id: "del-b-1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_b_failed),
                now_ms: T0 + 200,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                    reason: ReviewEntitlementRevocationReason::PaymentFailed,
                },
            }
        );

        let mid_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            snapshots: &[snap_a.clone(), snap_b_failed],
            now_ms: T0 + 250,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert!(!mid_eval.quorum.approved);
        assert_eq!(
            mid_eval.slots[0].status,
            SlotRetentionStatus::Retained {
                attempt_id: "a-1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-b",
                attempt_id: "b-2",
                candidate: &cand_b_backup,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_g),
                now_ms: T0 + 300,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue b backup");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-b",
            attempt_id: "b-2",
            snapshot: Some(&snap_g),
            now_ms: T0 + 310,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-2",
                round_number: 1,
                slot_id: "slot-b",
                attempt_id: "b-2",
                delivery_id: "del-b-2",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_g),
                now_ms: T0 + 400,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "b-2".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let same_sha_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
            snapshots: &[snap_a.clone(), snap_g.clone()],
            now_ms: T0 + 450,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert!(same_sha_eval.quorum.approved);
        assert_eq!(same_sha_eval.quorum.distinct_approved_providers, 2);

        let changed_sha_eval =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_2,
                current_target_tree_hash: TREE_2,
                current_owner_id: "owner-1",
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
                snapshots: &[snap_a.clone(), snap_g.clone()],
                now_ms: T0 + 450,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!changed_sha_eval.quorum.approved);
        assert!(!changed_sha_eval.target_matches);
        assert_eq!(
            changed_sha_eval.slots[0].status,
            SlotRetentionStatus::DroppedTargetChanged {
                attempt_id: "a-1".to_string(),
            }
        );

        let unknown_slot_a_eval =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
                snapshots: core::slice::from_ref(&snap_g),
                now_ms: T0 + 450,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!unknown_slot_a_eval.quorum.approved);
        assert_eq!(
            unknown_slot_a_eval.slots[0].status,
            SlotRetentionStatus::HeldVerificationUnknown {
                attempt_id: "a-1".to_string(),
                reason: ReviewEntitlementUnknownReason::Unverified,
            }
        );

        let mut snap_a_deleted = snap_a;
        snap_a_deleted.status = ReviewEntitlementStatus::Revoked {
            reason: ReviewEntitlementRevocationReason::AccountDeleted,
        };
        let revoked_slot_a_eval =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
                snapshots: &[snap_a_deleted, snap_g],
                now_ms: T0 + 450,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!revoked_slot_a_eval.quorum.approved);
        assert_eq!(
            revoked_slot_a_eval.slots[0].status,
            SlotRetentionStatus::DroppedEntitlementRevoked {
                attempt_id: "a-1".to_string(),
                reason: ReviewEntitlementRevocationReason::AccountDeleted,
            }
        );
    }

    #[test]
    fn unsafe_credential_like_owner_or_account_identifiers_are_rejected_without_leakage() {
        let bearer_owner = "Bearer secret-session-token";
        let path_account = "/Users/owner/.credentials/key.json";
        let vault_owner = "vault:acc-c1";

        assert!(!is_safe_review_owner_id(bearer_owner));
        assert!(!is_safe_review_owner_id(vault_owner));
        assert!(!is_safe_review_subject_account_id(path_account));

        let err = ReviewRoundLedger::new("run-s", 1, 3, bearer_owner, SHA_1, TREE_1, &["slot-a"])
            .expect_err("bearer owner rejected");
        assert_eq!(err.code, ReviewLedgerErrorCode::InvalidOwnerId);
        let err_repr = alloc::format!("{err:?} {err}");
        assert!(!err_repr.contains(bearer_owner));
        assert!(!err_repr.contains("secret-session"));

        let verdict = evaluate_review_entitlement(&ReviewEntitlementCheckInput {
            checkpoint: ReviewEntitlementCheckpoint::Queued,
            expected_owner_id: "owner-1",
            candidate: &cand("claude", path_account, "claude-opus-5-5"),
            expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
            bound_epoch: None,
            snapshot: None,
            now_ms: T0,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            verdict,
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
            }
        );
        let verdict_repr = alloc::format!("{verdict:?}");
        assert!(!verdict_repr.contains(path_account));
    }

    #[test]
    fn held_at_adoption_blocks_success_until_fresh_valid_recheck_and_blocks_outcome_swap() {
        let mut ledger =
            ReviewRoundLedger::new("run-3", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round");
        let candidate = cand("claude", "acc-c1", "claude-opus-5-5");
        let fresh_snap = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 1_000);
        let mut unknown_snap = fresh_snap.clone();
        unknown_snap.status = ReviewEntitlementStatus::Unknown {
            reason: ReviewEntitlementUnknownReason::ProviderCheckFailed,
        };

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-h1",
                candidate: &candidate,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&fresh_snap),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-h1",
            snapshot: Some(&fresh_snap),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });

        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-3",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-h1",
                delivery_id: "del-h1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&unknown_snap),
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::HeldPendingVerification {
                attempt_id: "att-h1".to_string(),
                reason: ReviewEntitlementUnknownReason::ProviderCheckFailed,
            }
        );

        let held_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            snapshots: core::slice::from_ref(&unknown_snap),
            now_ms: T0 + 60,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert!(!held_eval.quorum.approved);

        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-3",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-h1",
                delivery_id: "del-h2",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::RequestChanges,
                snapshot: Some(&fresh_snap),
                now_ms: T0 + 70,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::OutcomeConflictOnRecheck,
            }
        );

        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-3",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-h1",
                delivery_id: "del-h3",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&fresh_snap),
                now_ms: T0 + 80,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-h1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );
    }

    #[test]
    fn request_changes_cannot_be_cleared_by_queuing_fallback_attempt() {
        let mut ledger =
            ReviewRoundLedger::new("run-4", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round");
        let cand_a = cand("claude", "acc-c1", "claude-opus-5-5");
        let cand_b = cand("codex", "acc-x1", "gpt-6-3-astra");
        let snap_a = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 1_000);
        let snap_b = active_snap("codex", "acc-x1", "owner-1", 1, T0 - 1_000);

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-1",
            snapshot: Some(&snap_a),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-4",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-1",
                delivery_id: "del-rc",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::RequestChanges,
                snapshot: Some(&snap_a),
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-1".to_string(),
                outcome: SlotReviewOutcome::RequestChanges,
            }
        );

        let err = ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-2",
                candidate: &cand_b,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect_err("cannot overwrite request_changes");
        assert_eq!(
            err.code,
            ReviewLedgerErrorCode::CannotOverwriteRequestChanges
        );
    }

    #[test]
    fn full_owner_transfer_and_owner_tampering_fail_closed_across_checkpoints_and_retention() {
        let mut ledger =
            ReviewRoundLedger::new("run-owner", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round");
        let cand_a = cand("claude", "acc-c1", "claude-opus-5-5");
        let snap_owner1 = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 500);
        let snap_owner2 = active_snap("claude", "acc-c1", "owner-2", 1, T0 - 500);

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-o1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_owner1),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue o1");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-o1",
            snapshot: Some(&snap_owner1),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-owner",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-o1",
                delivery_id: "del-o1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_owner1),
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-o1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let full_transfer_eval =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-2",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: core::slice::from_ref(&snap_owner2),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!full_transfer_eval.quorum.approved);
        assert_eq!(
            full_transfer_eval.slots[0].status,
            SlotRetentionStatus::DroppedEntitlementRevoked {
                attempt_id: "att-o1".to_string(),
                reason: ReviewEntitlementRevocationReason::OwnerChanged,
            }
        );

        let unsafe_owner_eval =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "Bearer invalid-owner",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: core::slice::from_ref(&snap_owner1),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!unsafe_owner_eval.quorum.approved);
        assert_eq!(
            unsafe_owner_eval.slots[0].status,
            SlotRetentionStatus::HeldVerificationUnknown {
                attempt_id: "att-o1".to_string(),
                reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
            }
        );

        let mut exec_tampered =
            ReviewRoundLedger::new("run-owner-2", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round 2");
        exec_tampered
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-t1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_owner1),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue t1");
        exec_tampered.attempts[0].owner_id = "owner-2".to_string();
        assert_eq!(
            exec_tampered.begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-t1",
                snapshot: Some(&snap_owner1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAttemptTransition::Invalidated {
                attempt_id: "att-t1".to_string(),
                reason: ReviewAttemptInvalidationReason::OwnerChanged,
            }
        );

        let mut adopt_tampered =
            ReviewRoundLedger::new("run-owner-3", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round 3");
        adopt_tampered
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-t2",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_owner1),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue t2");
        adopt_tampered.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-t2",
            snapshot: Some(&snap_owner1),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        adopt_tampered.attempts[0].owner_id = "owner-2".to_string();
        assert_eq!(
            adopt_tampered.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-owner-3",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-t2",
                delivery_id: "del-t2",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_owner1),
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::EntitlementRevokedAtAdoption {
                    reason: ReviewEntitlementRevocationReason::OwnerChanged,
                },
            }
        );
    }

    #[test]
    fn duplicate_snapshots_fail_closed_without_first_match_shadowing() {
        let mut ledger =
            ReviewRoundLedger::new("run-dup", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round");
        let cand_a = cand("claude", "acc-c1", "claude-opus-5-5");
        let snap_active = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 500);
        let mut snap_revoked = snap_active.clone();
        snap_revoked.status = ReviewEntitlementStatus::Revoked {
            reason: ReviewEntitlementRevocationReason::LoggedOut,
        };
        let mut snap_unknown = snap_active.clone();
        snap_unknown.status = ReviewEntitlementStatus::Unknown {
            reason: ReviewEntitlementUnknownReason::ProviderCheckFailed,
        };
        let mut snap_ending_conflict = snap_active.clone();
        snap_ending_conflict.status = ReviewEntitlementStatus::EndingAtPeriodEnd {
            period_end_ms: Some(T0 + 60_000),
            period_end_invalid: false,
        };

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-d1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_active),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue d1");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-d1",
            snapshot: Some(&snap_active),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert_eq!(
            ledger.adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: "run-dup",
                round_number: 1,
                slot_id: "slot-a",
                attempt_id: "att-d1",
                delivery_id: "del-d1",
                delivered_sha: SHA_1,
                delivered_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                snapshot: Some(&snap_active),
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewAdoptionDecision::Adopted {
                attempt_id: "att-d1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );

        let active_then_revoked =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: &[snap_active.clone(), snap_revoked],
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!active_then_revoked.quorum.approved);
        assert_eq!(
            active_then_revoked.slots[0].status,
            SlotRetentionStatus::DroppedEntitlementRevoked {
                attempt_id: "att-d1".to_string(),
                reason: ReviewEntitlementRevocationReason::LoggedOut,
            }
        );

        let active_then_unknown =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: &[snap_active.clone(), snap_unknown],
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!active_then_unknown.quorum.approved);
        assert_eq!(
            active_then_unknown.slots[0].status,
            SlotRetentionStatus::HeldVerificationUnknown {
                attempt_id: "att-d1".to_string(),
                reason: ReviewEntitlementUnknownReason::ProviderCheckFailed,
            }
        );

        let active_then_conflicting_valid =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: &[snap_active.clone(), snap_ending_conflict],
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(!active_then_conflicting_valid.quorum.approved);
        assert_eq!(
            active_then_conflicting_valid.slots[0].status,
            SlotRetentionStatus::HeldVerificationUnknown {
                attempt_id: "att-d1".to_string(),
                reason: ReviewEntitlementUnknownReason::Unverified,
            }
        );

        let identical_valid_dups =
            ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                current_target_sha: SHA_1,
                current_target_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                floor: ReviewFloor::Single,
                min_approvals: 1,
                snapshots: &[snap_active.clone(), snap_active],
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            });
        assert!(identical_valid_dups.quorum.approved);
        assert_eq!(
            identical_valid_dups.slots[0].status,
            SlotRetentionStatus::Retained {
                attempt_id: "att-d1".to_string(),
                outcome: SlotReviewOutcome::Approve,
            }
        );
    }

    #[test]
    fn unknown_billing_mode_and_empty_or_invalid_provider_fail_closed() {
        let valid_cand = cand("claude", "acc-c1", "claude-opus-5-5");
        let mut snap_unknown_billing = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 500);
        snap_unknown_billing.billing_mode = ReviewCandidateBillingMode::Unknown;

        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &valid_cand,
                expected_billing_mode: None,
                bound_epoch: None,
                snapshot: Some(&snap_unknown_billing),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::Unverified,
            }
        );

        let snap_sub = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 500);
        assert_eq!(
            evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                checkpoint: ReviewEntitlementCheckpoint::Queued,
                expected_owner_id: "owner-1",
                candidate: &valid_cand,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Unknown),
                bound_epoch: None,
                snapshot: Some(&snap_sub),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            }),
            ReviewEntitlementVerdict::Unknown {
                reason: ReviewEntitlementUnknownReason::Unverified,
            }
        );

        for bad_provider in ["", "   ", "../claude", "claude;bad"] {
            let bad_cand = cand(bad_provider, "acc-c1", "claude-opus-5-5");
            let bad_snap = active_snap(bad_provider, "acc-c1", "owner-1", 1, T0 - 500);
            assert_eq!(
                evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                    checkpoint: ReviewEntitlementCheckpoint::Queued,
                    expected_owner_id: "owner-1",
                    candidate: &bad_cand,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    bound_epoch: None,
                    snapshot: Some(&bad_snap),
                    now_ms: T0,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                }),
                ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
                }
            );
            assert_eq!(
                evaluate_review_entitlement(&ReviewEntitlementCheckInput {
                    checkpoint: ReviewEntitlementCheckpoint::Queued,
                    expected_owner_id: "owner-1",
                    candidate: &valid_cand,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    bound_epoch: None,
                    snapshot: Some(&bad_snap),
                    now_ms: T0,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                }),
                ReviewEntitlementVerdict::Unknown {
                    reason: ReviewEntitlementUnknownReason::InvalidSubjectIdentifier,
                }
            );
        }
    }

    #[test]
    fn revoked_queue_supersedes_prior_active_and_invalidated_round_blocks_requeue() {
        let mut ledger =
            ReviewRoundLedger::new("run-stale", 1, 3, "owner-1", SHA_1, TREE_1, &["slot-a"])
                .expect("round");
        let cand_a = cand("claude", "acc-c1", "claude-opus-5-5");
        let cand_b = cand("codex", "acc-x1", "gpt-6-3-astra");
        let snap_a = active_snap("claude", "acc-c1", "owner-1", 1, T0 - 500);
        let mut snap_b_revoked = active_snap("codex", "acc-x1", "owner-1", 1, T0 - 500);
        snap_b_revoked.status = ReviewEntitlementStatus::Revoked {
            reason: ReviewEntitlementRevocationReason::PaymentFailed,
        };

        ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-1",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect("queue att-1");
        ledger.begin_slot_attempt_execution(&BeginSlotAttemptInput {
            slot_id: "slot-a",
            attempt_id: "att-1",
            snapshot: Some(&snap_a),
            now_ms: T0 + 10,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });

        assert_eq!(
            ledger
                .queue_slot_attempt(&QueueSlotAttemptInput {
                    slot_id: "slot-a",
                    attempt_id: "att-2",
                    candidate: &cand_b,
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_b_revoked),
                    now_ms: T0 + 20,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .expect("queue revoked att-2"),
            ReviewAttemptTransition::Invalidated {
                attempt_id: "att-2".to_string(),
                reason: ReviewAttemptInvalidationReason::EntitlementRevoked {
                    reason: ReviewEntitlementRevocationReason::PaymentFailed,
                },
            }
        );
        assert_eq!(
            ledger.attempts[0].status,
            ReviewAttemptStatus::Invalidated {
                reason: ReviewAttemptInvalidationReason::SupersededByNewAttempt,
                invalidated_at_ms: T0 + 20,
            }
        );

        let invalidated_on_sha = ledger.invalidate_for_target_change(SHA_2, TREE_2, T0 + 30);
        assert_eq!(invalidated_on_sha, 0);
        assert_eq!(
            ledger.invalidated_reason,
            Some(ReviewAttemptInvalidationReason::TargetShaChanged)
        );

        let err = ledger
            .queue_slot_attempt(&QueueSlotAttemptInput {
                slot_id: "slot-a",
                attempt_id: "att-3",
                candidate: &cand_a,
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .expect_err("requeue on invalidated round must fail");
        assert_eq!(err.code, ReviewLedgerErrorCode::RoundInvalidated);

        let stale_eval = ledger.evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
            current_target_sha: SHA_1,
            current_target_tree_hash: TREE_1,
            current_owner_id: "owner-1",
            floor: ReviewFloor::Single,
            min_approvals: 1,
            snapshots: core::slice::from_ref(&snap_a),
            now_ms: T0 + 50,
            max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
        });
        assert!(!stale_eval.target_matches);
        assert!(!stale_eval.quorum.approved);
    }
}
