use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use serde::{Deserialize, Serialize};

use crate::normalize_provider_key;
use crate::review_entitlement::{
    BeginSlotAttemptInput, QueueSlotAttemptInput, ReviewAdoptionDecision, ReviewAdoptionRejection,
    ReviewAttemptDelivery, ReviewAttemptStatus, ReviewAttemptTransition, ReviewEntitlementSnapshot,
    ReviewEntitlementUnknownReason, ReviewLedgerError, ReviewRoundLedger, RoundRetentionEvalInput,
    RoundRetentionSummary, SlotRetentionStatus, is_safe_review_owner_id,
    is_safe_review_provider_token, is_safe_review_runtime_id, is_safe_review_sha,
    is_safe_review_subject_account_id,
};
use crate::review_policy::{
    ReviewCandidate, ReviewFloor, ReviewPolicy, ReviewQuorumSummary, ReviewSupportCatalog,
    SlotReviewOutcome, effective_max_parallel, is_review_round_cap_reached,
    is_safe_review_effort_token, is_safe_review_model_token, is_valid_review_max_rounds,
    next_review_round_within, validate_review_policy,
};
use crate::review_quota::{canonical_account_key, catalog_models_equivalent};

const MAX_FINDING_PATH_LEN: usize = 512;
const MAX_FINDING_SUMMARY_LEN: usize = 1024;
const MAX_WORKTREE_KEY_LEN: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewRoundErrorCode {
    InvalidRunId,
    InvalidOwnerId,
    InvalidRoundId,
    InvalidTargetSha,
    InvalidTargetTreeHash,
    InvalidPolicy,
    RoundCapReached,
    UnchangedTargetAfterRequestChanges,
    NoActiveRound,
    UnknownSlotId,
    UnknownAttemptId,
    UnauthorizedCandidate,
    CandidateAlreadyUsedInRound,
    CandidateOutOfPinnedOrder,
    ParallelConcurrencyCapReached,
    InvalidFinding,
    RoundIncomplete,
    LedgerError,
}

impl ReviewRoundErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRunId => "invalid_run_id",
            Self::InvalidOwnerId => "invalid_owner_id",
            Self::InvalidRoundId => "invalid_round_id",
            Self::InvalidTargetSha => "invalid_target_sha",
            Self::InvalidTargetTreeHash => "invalid_target_tree_hash",
            Self::InvalidPolicy => "invalid_policy",
            Self::RoundCapReached => "round_cap_reached",
            Self::UnchangedTargetAfterRequestChanges => "unchanged_target_after_request_changes",
            Self::NoActiveRound => "no_active_round",
            Self::UnknownSlotId => "unknown_slot_id",
            Self::UnknownAttemptId => "unknown_attempt_id",
            Self::UnauthorizedCandidate => "unauthorized_candidate",
            Self::CandidateAlreadyUsedInRound => "candidate_already_used_in_round",
            Self::CandidateOutOfPinnedOrder => "candidate_out_of_pinned_order",
            Self::ParallelConcurrencyCapReached => "parallel_concurrency_cap_reached",
            Self::InvalidFinding => "invalid_finding",
            Self::RoundIncomplete => "round_incomplete",
            Self::LedgerError => "ledger_error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRoundError {
    pub code: ReviewRoundErrorCode,
    pub message: String,
}

impl ReviewRoundError {
    pub fn new(code: ReviewRoundErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ReviewRoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl From<ReviewLedgerError> for ReviewRoundError {
    fn from(err: ReviewLedgerError) -> Self {
        Self::new(ReviewRoundErrorCode::LedgerError, err.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSlotIsolationKey {
    pub run_id: String,
    pub round: u8,
    pub slot_id: String,
    pub attempt_id: String,
}

impl ReviewSlotIsolationKey {
    pub fn canonical_workspace_key(&self) -> String {
        format!(
            "review/{}/r{}/{}/{}",
            self.run_id, self.round, self.slot_id, self.attempt_id
        )
    }
}

pub fn is_safe_review_worktree_key(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_WORKTREE_KEY_LEN
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.contains("..")
        || trimmed.contains('\\')
        || trimmed.contains("//")
    {
        return false;
    }
    trimmed.split('/').all(|segment| {
        let seg_bytes = segment.as_bytes();
        !seg_bytes.is_empty()
            && seg_bytes[0].is_ascii_alphanumeric()
            && seg_bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewObservedExecution {
    pub provider: String,
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_resolved: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub worktree_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMismatchReason {
    InvalidObservedIdentity,
    ProviderMismatch,
    AccountMismatch,
    ModelMismatch,
    EffortMismatch,
    WorktreeKeyMismatch,
}

fn models_match_with_catalog(
    provider: &str,
    expected: &str,
    observed: &str,
    catalog: Option<&ReviewSupportCatalog>,
) -> bool {
    let exp = expected.trim();
    let obs = observed.trim();
    if exp.is_empty() || obs.is_empty() {
        return false;
    }
    if let Some(cat) = catalog {
        catalog_models_equivalent(cat, provider, exp, obs)
    } else {
        exp.eq_ignore_ascii_case(obs)
    }
}

fn normalized_optional_token(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn candidates_equivalent(
    left: &ReviewCandidate,
    right: &ReviewCandidate,
    catalog: Option<&ReviewSupportCatalog>,
) -> bool {
    let left_key = canonical_account_key(&left.provider, &left.account_id);
    let right_key = canonical_account_key(&right.provider, &right.account_id);
    if left_key != right_key {
        return false;
    }
    let model_eq = match (
        normalized_optional_token(left.model.as_deref()),
        normalized_optional_token(right.model.as_deref()),
    ) {
        (None, None) => true,
        (Some(l), Some(r)) => models_match_with_catalog(&left_key.0, l, r, catalog),
        _ => false,
    };
    if !model_eq {
        return false;
    }
    match (
        normalized_optional_token(left.effort.as_deref()),
        normalized_optional_token(right.effort.as_deref()),
    ) {
        (None, None) => true,
        (Some(l), Some(r)) => l.eq_ignore_ascii_case(r),
        _ => false,
    }
}

pub fn verify_slot_execution_identity(
    assigned: &ReviewCandidate,
    expected_isolation: &ReviewSlotIsolationKey,
    observed: &ReviewObservedExecution,
    catalog: Option<&ReviewSupportCatalog>,
) -> Result<(), ExecutionMismatchReason> {
    if !is_safe_review_provider_token(&assigned.provider)
        || !is_safe_review_provider_token(&observed.provider)
        || !is_safe_review_subject_account_id(&assigned.account_id)
        || !is_safe_review_subject_account_id(&observed.account_id)
        || !is_safe_review_worktree_key(&observed.worktree_key)
    {
        return Err(ExecutionMismatchReason::InvalidObservedIdentity);
    }

    let expected_provider = normalize_provider_key(&assigned.provider);
    let observed_provider = normalize_provider_key(&observed.provider);
    if expected_provider != observed_provider {
        return Err(ExecutionMismatchReason::ProviderMismatch);
    }

    if canonical_account_key(&assigned.provider, &assigned.account_id)
        != canonical_account_key(&observed.provider, &observed.account_id)
    {
        return Err(ExecutionMismatchReason::AccountMismatch);
    }

    if observed.worktree_key.trim() != expected_isolation.canonical_workspace_key() {
        return Err(ExecutionMismatchReason::WorktreeKeyMismatch);
    }

    let obs_model_raw = observed
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let obs_resolved_raw = observed
        .model_resolved
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let obs_effort_raw = observed
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if obs_model_raw.is_some_and(|m| !is_safe_review_model_token(m))
        || obs_resolved_raw.is_some_and(|m| !is_safe_review_model_token(m))
        || obs_effort_raw.is_some_and(|e| !is_safe_review_effort_token(e))
    {
        return Err(ExecutionMismatchReason::InvalidObservedIdentity);
    }

    if let Some(expected_model) = assigned
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if obs_model_raw.is_none() && obs_resolved_raw.is_none() {
            return Err(ExecutionMismatchReason::ModelMismatch);
        }
        let primary_ok = obs_model_raw.is_none_or(|m| {
            models_match_with_catalog(&expected_provider, expected_model, m, catalog)
        });
        let resolved_ok = obs_resolved_raw.is_none_or(|r| {
            models_match_with_catalog(&expected_provider, expected_model, r, catalog)
        });
        if !primary_ok || !resolved_ok {
            return Err(ExecutionMismatchReason::ModelMismatch);
        }
    }

    if let Some(expected_effort) = assigned
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(observed_effort) = obs_effort_raw else {
            return Err(ExecutionMismatchReason::EffortMismatch);
        };
        if !expected_effort.eq_ignore_ascii_case(observed_effort) {
            return Err(ExecutionMismatchReason::EffortMismatch);
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewFindingSeverity {
    Info,
    Minor,
    Major,
    Blocking,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding_key: Option<String>,
    pub file_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub severity: ReviewFindingSeverity,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFindingProvenance {
    pub slot_id: String,
    pub attempt_id: String,
    pub provider: String,
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregatedReviewFinding {
    pub canonical_key: String,
    pub file_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub severity: ReviewFindingSeverity,
    pub summary: String,
    pub sources: Vec<ReviewFindingProvenance>,
}

fn normalize_finding(raw: &ReviewFinding) -> Result<ReviewFinding, ReviewRoundError> {
    let file_path = raw.file_path.trim();
    if file_path.is_empty()
        || file_path.len() > MAX_FINDING_PATH_LEN
        || file_path.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(ReviewRoundError::new(
            ReviewRoundErrorCode::InvalidFinding,
            "Review finding file_path is invalid",
        ));
    }
    let summary = raw.summary.trim();
    if summary.is_empty()
        || summary.len() > MAX_FINDING_SUMMARY_LEN
        || summary.bytes().any(|b| b == 0 || b == 0x7f)
    {
        return Err(ReviewRoundError::new(
            ReviewRoundErrorCode::InvalidFinding,
            "Review finding summary is invalid",
        ));
    }
    let finding_key = raw
        .finding_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.len() > 128 || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
                Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::InvalidFinding,
                    "Review finding key is invalid",
                ))
            } else {
                Ok(s.to_ascii_lowercase())
            }
        })
        .transpose()?;
    Ok(ReviewFinding {
        finding_key,
        file_path: file_path.to_string(),
        line: raw.line,
        severity: raw.severity,
        summary: summary.to_string(),
    })
}

fn canonical_finding_key(finding: &ReviewFinding) -> String {
    if let Some(key) = finding.finding_key.as_deref() {
        return format!("key:{key}");
    }
    let normalized_summary: String = finding
        .summary
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let line_part = finding
        .line
        .map(|n| n.to_string())
        .unwrap_or_else(|| "none".to_string());
    format!(
        "loc:{}:{}:{}",
        finding.file_path.to_ascii_lowercase(),
        line_part,
        normalized_summary
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundSlotDispatchSpec {
    pub slot_id: String,
    pub attempt_id: String,
    pub isolation: ReviewSlotIsolationKey,
    pub worktree_key: String,
    pub candidate: ReviewCandidate,
    pub target_sha: String,
    pub target_tree_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRoundRecord {
    pub round: u8,
    pub round_id: String,
    pub ledger: ReviewRoundLedger,
    #[serde(default)]
    pub isolation_keys: BTreeMap<String, ReviewSlotIsolationKey>,
    #[serde(default)]
    pub attempt_findings: BTreeMap<String, Vec<ReviewFinding>>,
    #[serde(default)]
    pub terminal_failures: BTreeMap<String, SlotReviewOutcome>,
    #[serde(default)]
    pub execution_mismatches: BTreeMap<String, ExecutionMismatchReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRunSession {
    pub run_id: String,
    pub owner_id: String,
    pub policy: ReviewPolicy,
    pub floor: ReviewFloor,
    pub min_approvals: u8,
    pub runner_parallel_cap: usize,
    pub effective_max_parallel: usize,
    #[serde(default)]
    pub rounds: Vec<ReviewRoundRecord>,
}

pub struct NewReviewRunSessionInput<'a> {
    pub run_id: &'a str,
    pub owner_id: &'a str,
    pub policy: &'a ReviewPolicy,
    pub catalog: &'a ReviewSupportCatalog,
    pub floor: ReviewFloor,
    pub min_approvals: u8,
}

pub struct OpenReviewRoundInput<'a> {
    pub round_id: &'a str,
    pub target_sha: &'a str,
    pub target_tree_hash: &'a str,
    pub now_ms: i64,
}

pub struct QueueRoundSlotInput<'a> {
    pub slot_id: &'a str,
    pub attempt_id: &'a str,
    pub candidate: &'a ReviewCandidate,
    pub catalog: Option<&'a ReviewSupportCatalog>,
    pub expected_billing_mode: Option<crate::review_quota::ReviewCandidateBillingMode>,
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

pub struct SubmitSlotResultInput<'a> {
    pub delivery_id: &'a str,
    pub slot_id: &'a str,
    pub attempt_id: &'a str,
    pub observed_execution: &'a ReviewObservedExecution,
    pub catalog: Option<&'a ReviewSupportCatalog>,
    pub target_sha: &'a str,
    pub target_tree_hash: &'a str,
    pub outcome: SlotReviewOutcome,
    pub findings: &'a [ReviewFinding],
    pub snapshot: Option<&'a ReviewEntitlementSnapshot>,
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlotSubmissionOutcome {
    Adopted {
        attempt_id: String,
        outcome: SlotReviewOutcome,
        findings_recorded: usize,
    },
    DuplicateDelivery {
        attempt_id: String,
    },
    HeldForVerification {
        attempt_id: String,
        reason: ReviewEntitlementUnknownReason,
    },
    RejectedExecutionMismatch {
        attempt_id: String,
        reason: ExecutionMismatchReason,
    },
    RecordedNonApprovalOutcome {
        attempt_id: String,
        outcome: SlotReviewOutcome,
    },
    Rejected {
        attempt_id: String,
        reason: ReviewAdoptionRejection,
    },
}

pub struct MergeGateEvaluationInput<'a> {
    pub current_head_sha: &'a str,
    pub current_head_tree_hash: &'a str,
    pub current_owner_id: &'a str,
    pub snapshots: &'a [ReviewEntitlementSnapshot],
    pub now_ms: i64,
    pub max_verification_age_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeBlockReason {
    NoActiveRound,
    RoundInvalidated,
    TargetHeadChanged,
    RequiredSlotIncompleteOrFailed,
    EntitlementRevoked,
    EntitlementVerificationUnknown,
    RequestChangesPresent,
    BlockingOrMajorFindingsPresent,
    QuorumNotMet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AutoMergeDecision {
    Allowed {
        round: u8,
        approved_sha: String,
        approved_tree_hash: String,
        distinct_approved_providers: usize,
        required_approvals: u8,
    },
    Blocked {
        round: u8,
        reason: MergeBlockReason,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RoundNextAction {
    ReadyToMerge,
    AwaitRemainingSlots,
    HoldForEntitlementRecheck,
    ReReviewOnNewCommit { next_round: u8, max_rounds: u8 },
    NeedsHuman { reason: MergeBlockReason },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMergeGateDecision {
    pub round: u8,
    pub max_rounds: u8,
    pub effective_max_parallel: usize,
    pub target_matches: bool,
    pub all_slots_settled: bool,
    pub auto_merge: AutoMergeDecision,
    pub next_action: RoundNextAction,
    pub quorum: ReviewQuorumSummary,
    pub retention: RoundRetentionSummary,
    #[serde(default)]
    pub aggregated_findings: Vec<AggregatedReviewFinding>,
}

impl ReviewRunSession {
    pub fn new(input: &NewReviewRunSessionInput<'_>) -> Result<Self, ReviewRoundError> {
        let run_id = input.run_id.trim();
        if !is_safe_review_runtime_id(run_id) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidRunId,
                "Invalid review run identifier",
            ));
        }
        let owner_id = input.owner_id.trim();
        if !is_safe_review_owner_id(owner_id) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidOwnerId,
                "Invalid review owner identifier",
            ));
        }

        let validated_policy =
            validate_review_policy(input.policy, input.catalog).map_err(|err| {
                ReviewRoundError::new(ReviewRoundErrorCode::InvalidPolicy, err.message)
            })?;
        if !is_valid_review_max_rounds(validated_policy.max_rounds)
            || validated_policy.slots.iter().any(|s| s.id.contains(".."))
        {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidPolicy,
                "Invalid max_rounds or unsafe slot identifier in review policy",
            ));
        }

        let eff_parallel = effective_max_parallel(
            validated_policy.parallel,
            validated_policy.slots.len(),
            input.catalog.runner_parallel_cap,
        );

        Ok(Self {
            run_id: run_id.to_string(),
            owner_id: owner_id.to_string(),
            policy: validated_policy,
            floor: input.floor,
            min_approvals: input.min_approvals,
            runner_parallel_cap: input.catalog.runner_parallel_cap,
            effective_max_parallel: eff_parallel,
            rounds: Vec::new(),
        })
    }

    pub fn active_round(&self) -> Option<&ReviewRoundRecord> {
        self.rounds.last()
    }

    fn active_round_mut(&mut self) -> Result<&mut ReviewRoundRecord, ReviewRoundError> {
        self.rounds.last_mut().ok_or_else(|| {
            ReviewRoundError::new(
                ReviewRoundErrorCode::NoActiveRound,
                "No review round has been opened",
            )
        })
    }

    pub fn rounds_used(&self) -> usize {
        self.rounds.len()
    }

    pub fn can_open_next_round(&self) -> bool {
        next_review_round_within(self.rounds.len(), self.policy.max_rounds).is_some()
    }

    pub fn open_round(&mut self, input: &OpenReviewRoundInput<'_>) -> Result<u8, ReviewRoundError> {
        let Some(next_round) = next_review_round_within(self.rounds.len(), self.policy.max_rounds)
        else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::RoundCapReached,
                format!(
                    "Review round cap ({}) reached; escalating to needs_human",
                    self.policy.max_rounds
                ),
            ));
        };

        let round_id = input.round_id.trim();
        if !is_safe_review_runtime_id(round_id)
            || self.rounds.iter().any(|r| r.round_id == round_id)
        {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidRoundId,
                "Invalid or duplicate review round identifier",
            ));
        }
        let target_sha = input.target_sha.trim();
        if !is_safe_review_sha(target_sha) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidTargetSha,
                "Invalid target commit SHA",
            ));
        }
        let target_tree_hash = input.target_tree_hash.trim();
        if !is_safe_review_sha(target_tree_hash) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidTargetTreeHash,
                "Invalid target tree hash",
            ));
        }

        if let Some(prev) = self.rounds.last() {
            let same_sha = prev.ledger.target_sha.eq_ignore_ascii_case(target_sha);
            let same_tree = prev
                .ledger
                .target_tree_hash
                .eq_ignore_ascii_case(target_tree_hash);
            if same_sha && same_tree {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::UnchangedTargetAfterRequestChanges,
                    "New review round requires a new commit SHA or tree hash",
                ));
            }
        }

        let slot_ids: Vec<&str> = self
            .policy
            .slots
            .iter()
            .map(|slot| slot.id.as_str())
            .collect();
        let ledger = ReviewRoundLedger::new(
            &self.run_id,
            next_round,
            self.policy.max_rounds,
            &self.owner_id,
            target_sha,
            target_tree_hash,
            &slot_ids,
        )?;

        if let Some(prev) = self.rounds.last_mut()
            && prev.ledger.invalidated_reason.is_none()
        {
            prev.ledger
                .invalidate_for_target_change(target_sha, target_tree_hash, input.now_ms);
        }

        self.rounds.push(ReviewRoundRecord {
            round: next_round,
            round_id: round_id.to_string(),
            ledger,
            isolation_keys: BTreeMap::new(),
            attempt_findings: BTreeMap::new(),
            terminal_failures: BTreeMap::new(),
            execution_mismatches: BTreeMap::new(),
        });

        Ok(next_round)
    }

    pub fn invalidate_active_round_on_new_commit(
        &mut self,
        new_sha: &str,
        new_tree_hash: &str,
        now_ms: i64,
    ) -> Result<usize, ReviewRoundError> {
        let new_sha_trimmed = new_sha.trim();
        let new_tree_trimmed = new_tree_hash.trim();
        if !is_safe_review_sha(new_sha_trimmed) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidTargetSha,
                "Invalid new target commit SHA",
            ));
        }
        if !is_safe_review_sha(new_tree_trimmed) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidTargetTreeHash,
                "Invalid new target tree hash",
            ));
        }
        let active = self.active_round_mut()?;
        Ok(active
            .ledger
            .invalidate_for_target_change(new_sha_trimmed, new_tree_trimmed, now_ms))
    }

    pub fn queue_slot_attempt(
        &mut self,
        input: &QueueRoundSlotInput<'_>,
    ) -> Result<(ReviewAttemptTransition, Option<RoundSlotDispatchSpec>), ReviewRoundError> {
        let slot_id_trimmed = input.slot_id.trim();
        let Some(slot_policy) = self.policy.slots.iter().find(|s| s.id == slot_id_trimmed) else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::UnknownSlotId,
                "Slot is not declared in pinned review policy",
            ));
        };
        let pinned_order: Vec<&ReviewCandidate> = core::iter::once(&slot_policy.primary)
            .chain(slot_policy.backups.iter())
            .collect();
        let Some(requested_order_idx) = pinned_order
            .iter()
            .position(|pinned| candidates_equivalent(pinned, input.candidate, input.catalog))
        else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::UnauthorizedCandidate,
                "Candidate is not declared in this slot's pinned primary or backups",
            ));
        };
        let canonical_pinned = pinned_order[requested_order_idx].clone();

        let prior_max_order_idx = {
            let active_ref = self.rounds.last().ok_or_else(|| {
                ReviewRoundError::new(
                    ReviewRoundErrorCode::NoActiveRound,
                    "No review round has been opened",
                )
            })?;
            if active_ref
                .ledger
                .attempts
                .iter()
                .any(|a| candidates_equivalent(&a.candidate, &canonical_pinned, input.catalog))
            {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::CandidateAlreadyUsedInRound,
                    "Candidate combination was already used in this review round",
                ));
            }
            active_ref
                .ledger
                .attempts
                .iter()
                .filter(|a| a.slot_id == slot_id_trimmed)
                .filter_map(|a| {
                    pinned_order
                        .iter()
                        .position(|p| candidates_equivalent(p, &a.candidate, input.catalog))
                })
                .max()
        };
        if let Some(prev_max_idx) = prior_max_order_idx
            && requested_order_idx <= prev_max_idx
        {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::CandidateOutOfPinnedOrder,
                "Fallback candidates must advance monotonically in pinned primary/backups order",
            ));
        }

        let run_id = self.run_id.clone();
        let active = self.active_round_mut()?;
        let transition = active.ledger.queue_slot_attempt(&QueueSlotAttemptInput {
            slot_id: input.slot_id,
            attempt_id: input.attempt_id,
            candidate: &canonical_pinned,
            expected_billing_mode: input.expected_billing_mode,
            snapshot: input.snapshot,
            now_ms: input.now_ms,
            max_verification_age_ms: input.max_verification_age_ms,
        })?;

        if let ReviewAttemptTransition::Queued { ref attempt_id, .. } = transition {
            let slot_id = input.slot_id.trim().to_string();
            let isolation = ReviewSlotIsolationKey {
                run_id,
                round: active.round,
                slot_id: slot_id.clone(),
                attempt_id: attempt_id.clone(),
            };
            let worktree_key = isolation.canonical_workspace_key();
            active
                .isolation_keys
                .insert(attempt_id.clone(), isolation.clone());
            active.terminal_failures.remove(&slot_id);
            active.execution_mismatches.remove(attempt_id);
            let stored_candidate = active
                .ledger
                .attempts
                .iter()
                .find(|a| a.attempt_id == *attempt_id)
                .map(|a| a.candidate.clone())
                .unwrap_or_else(|| input.candidate.clone());
            let spec = RoundSlotDispatchSpec {
                slot_id,
                attempt_id: attempt_id.clone(),
                isolation,
                worktree_key,
                candidate: stored_candidate,
                target_sha: active.ledger.target_sha.clone(),
                target_tree_hash: active.ledger.target_tree_hash.clone(),
            };
            Ok((transition, Some(spec)))
        } else {
            Ok((transition, None))
        }
    }

    pub fn begin_slot_attempt_execution(
        &mut self,
        slot_id: &str,
        attempt_id: &str,
        snapshot: Option<&ReviewEntitlementSnapshot>,
        now_ms: i64,
        max_verification_age_ms: i64,
    ) -> Result<ReviewAttemptTransition, ReviewRoundError> {
        let policy_cap = effective_max_parallel(
            self.policy.parallel,
            self.policy.slots.len(),
            self.runner_parallel_cap,
        );
        let effective_cap = self.effective_max_parallel.min(policy_cap);
        let slot_id_trimmed = slot_id.trim();
        let attempt_id_trimmed = attempt_id.trim();

        let active = self.active_round_mut()?;
        let running_count = active
            .ledger
            .attempts
            .iter()
            .filter(|a| matches!(a.status, ReviewAttemptStatus::Running))
            .count();
        let target_already_running = active.ledger.attempts.iter().any(|a| {
            a.slot_id == slot_id_trimmed
                && a.attempt_id == attempt_id_trimmed
                && matches!(a.status, ReviewAttemptStatus::Running)
        });
        if effective_cap == 0 || (!target_already_running && running_count >= effective_cap) {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::ParallelConcurrencyCapReached,
                format!(
                    "Parallel review concurrency cap ({effective_cap}) reached ({running_count} running)"
                ),
            ));
        }
        Ok(active
            .ledger
            .begin_slot_attempt_execution(&BeginSlotAttemptInput {
                slot_id,
                attempt_id,
                snapshot,
                now_ms,
                max_verification_age_ms,
            }))
    }

    pub fn submit_slot_result(
        &mut self,
        input: &SubmitSlotResultInput<'_>,
    ) -> Result<SlotSubmissionOutcome, ReviewRoundError> {
        let mut normalized_findings = Vec::with_capacity(input.findings.len());
        for finding in input.findings {
            normalized_findings.push(normalize_finding(finding)?);
        }

        let run_id = self.run_id.clone();
        let active = self.active_round_mut()?;
        let slot_id = input.slot_id.trim();
        let attempt_id = input.attempt_id.trim();
        let delivery_id = input.delivery_id.trim();
        if !is_safe_review_runtime_id(delivery_id) {
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::InvalidDeliveryId,
            });
        }

        let Some(attempt_idx) = active
            .ledger
            .attempts
            .iter()
            .position(|a| a.slot_id == slot_id && a.attempt_id == attempt_id)
        else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::UnknownAttemptId,
                "Review slot attempt does not exist in active round",
            ));
        };

        if active.ledger.attempts[attempt_idx]
            .delivered_receipt_ids
            .contains(delivery_id)
        {
            return Ok(SlotSubmissionOutcome::DuplicateDelivery {
                attempt_id: attempt_id.to_string(),
            });
        }

        let latest_seq_for_slot = active
            .ledger
            .attempts
            .iter()
            .filter(|a| a.slot_id == slot_id)
            .map(|a| a.sequence)
            .max();
        if latest_seq_for_slot != Some(active.ledger.attempts[attempt_idx].sequence) {
            active.ledger.attempts[attempt_idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::SupersededAttempt,
            });
        }

        if let Some(reason) = active.ledger.invalidated_reason {
            active.ledger.attempts[attempt_idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
            });
        }

        match active.ledger.attempts[attempt_idx].status {
            ReviewAttemptStatus::Running => {}
            ReviewAttemptStatus::HeldAtAdoption {
                pending_outcome, ..
            } => {
                if matches!(
                    input.outcome,
                    SlotReviewOutcome::Pending
                        | SlotReviewOutcome::Running
                        | SlotReviewOutcome::Invalidated
                ) {
                    return Ok(SlotSubmissionOutcome::Rejected {
                        attempt_id: attempt_id.to_string(),
                        reason: ReviewAdoptionRejection::InvalidDeliveryOutcome,
                    });
                }
                if pending_outcome != input.outcome {
                    return Ok(SlotSubmissionOutcome::Rejected {
                        attempt_id: attempt_id.to_string(),
                        reason: ReviewAdoptionRejection::OutcomeConflictOnRecheck,
                    });
                }
            }
            ReviewAttemptStatus::Queued | ReviewAttemptStatus::HeldAtExecution { .. } => {
                return Ok(SlotSubmissionOutcome::Rejected {
                    attempt_id: attempt_id.to_string(),
                    reason: ReviewAdoptionRejection::AttemptNotRunning,
                });
            }
            ReviewAttemptStatus::Invalidated { reason, .. } => {
                active.ledger.attempts[attempt_idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                return Ok(SlotSubmissionOutcome::Rejected {
                    attempt_id: attempt_id.to_string(),
                    reason: ReviewAdoptionRejection::AttemptAlreadyInvalidated { reason },
                });
            }
            ReviewAttemptStatus::Adopted { .. } | ReviewAttemptStatus::Failed { .. } => {
                active.ledger.attempts[attempt_idx]
                    .delivered_receipt_ids
                    .insert(delivery_id.to_string());
                return Ok(SlotSubmissionOutcome::Rejected {
                    attempt_id: attempt_id.to_string(),
                    reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
                });
            }
        }

        if matches!(
            input.outcome,
            SlotReviewOutcome::Pending
                | SlotReviewOutcome::Running
                | SlotReviewOutcome::Invalidated
        ) {
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::InvalidDeliveryOutcome,
            });
        }

        if !input
            .target_sha
            .trim()
            .eq_ignore_ascii_case(&active.ledger.target_sha)
        {
            active.ledger.attempts[attempt_idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::TargetShaMismatch,
            });
        }

        if !input
            .target_tree_hash
            .trim()
            .eq_ignore_ascii_case(&active.ledger.target_tree_hash)
        {
            active.ledger.attempts[attempt_idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            return Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason: ReviewAdoptionRejection::TargetTreeMismatch,
            });
        }

        let assigned_candidate = active.ledger.attempts[attempt_idx].candidate.clone();
        let expected_isolation = active
            .isolation_keys
            .get(attempt_id)
            .cloned()
            .unwrap_or_else(|| ReviewSlotIsolationKey {
                run_id: run_id.clone(),
                round: active.round,
                slot_id: slot_id.to_string(),
                attempt_id: attempt_id.to_string(),
            });

        if let Err(mismatch) = verify_slot_execution_identity(
            &assigned_candidate,
            &expected_isolation,
            input.observed_execution,
            input.catalog,
        ) {
            active.ledger.attempts[attempt_idx]
                .delivered_receipt_ids
                .insert(delivery_id.to_string());
            active.ledger.attempts[attempt_idx].status = ReviewAttemptStatus::Failed {
                outcome: SlotReviewOutcome::Failed,
                failed_at_ms: input.now_ms,
            };
            active
                .execution_mismatches
                .insert(attempt_id.to_string(), mismatch);
            active
                .terminal_failures
                .insert(slot_id.to_string(), SlotReviewOutcome::Failed);
            return Ok(SlotSubmissionOutcome::RejectedExecutionMismatch {
                attempt_id: attempt_id.to_string(),
                reason: mismatch,
            });
        }

        let decision = active
            .ledger
            .adopt_slot_attempt_result(&ReviewAttemptDelivery {
                run_id: &run_id,
                round_number: active.round,
                slot_id,
                attempt_id,
                delivery_id,
                delivered_sha: input.target_sha,
                delivered_tree_hash: input.target_tree_hash,
                outcome: input.outcome,
                snapshot: input.snapshot,
                now_ms: input.now_ms,
                max_verification_age_ms: input.max_verification_age_ms,
            });

        match decision {
            ReviewAdoptionDecision::Adopted {
                attempt_id: adopted_id,
                outcome,
            } => {
                let count = normalized_findings.len();
                active
                    .attempt_findings
                    .insert(adopted_id.clone(), normalized_findings);
                active.terminal_failures.remove(slot_id);
                Ok(SlotSubmissionOutcome::Adopted {
                    attempt_id: adopted_id,
                    outcome,
                    findings_recorded: count,
                })
            }
            ReviewAdoptionDecision::RecordedFailure {
                attempt_id: failed_id,
                outcome,
            } => {
                active
                    .terminal_failures
                    .insert(slot_id.to_string(), outcome);
                Ok(SlotSubmissionOutcome::RecordedNonApprovalOutcome {
                    attempt_id: failed_id,
                    outcome,
                })
            }
            ReviewAdoptionDecision::HeldPendingVerification { attempt_id, reason } => {
                Ok(SlotSubmissionOutcome::HeldForVerification { attempt_id, reason })
            }
            ReviewAdoptionDecision::Rejected {
                reason: ReviewAdoptionRejection::DuplicateRedelivery,
            } => Ok(SlotSubmissionOutcome::DuplicateDelivery {
                attempt_id: attempt_id.to_string(),
            }),
            ReviewAdoptionDecision::Rejected { reason } => Ok(SlotSubmissionOutcome::Rejected {
                attempt_id: attempt_id.to_string(),
                reason,
            }),
        }
    }

    pub fn aggregate_active_round_findings(
        &self,
        retention: &RoundRetentionSummary,
    ) -> Result<Vec<AggregatedReviewFinding>, ReviewRoundError> {
        let Some(active) = self.rounds.last() else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::NoActiveRound,
                "No review round has been opened",
            ));
        };

        if retention.run_id != active.ledger.run_id
            || retention.round_number != active.round
            || active.round != active.ledger.round_number
            || !retention.target_matches
            || active.ledger.invalidated_reason.is_some()
        {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::RoundIncomplete,
                "Cannot aggregate findings for mismatched, drifted, or invalidated round",
            ));
        }

        let mut expected_slots = BTreeSet::new();
        for required_slot in &active.ledger.required_slot_ids {
            if required_slot.trim().is_empty() || !expected_slots.insert(required_slot.as_str()) {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::RoundIncomplete,
                    "Required slot list is empty or contains duplicate slot identifiers",
                ));
            }
        }
        if expected_slots.is_empty() {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::RoundIncomplete,
                "Cannot aggregate findings with no required slots",
            ));
        }

        let mut seen_slots = BTreeSet::new();
        let mut retained_attempts: Vec<(&str, &str)> = Vec::with_capacity(expected_slots.len());
        for entry in &retention.slots {
            if !expected_slots.contains(entry.slot_id.as_str())
                || !seen_slots.insert(entry.slot_id.as_str())
            {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::RoundIncomplete,
                    "Retention summary contains unknown or duplicate slot entries",
                ));
            }
            match &entry.status {
                SlotRetentionStatus::Retained { attempt_id, .. } => {
                    retained_attempts.push((entry.slot_id.as_str(), attempt_id.as_str()));
                }
                _ => {
                    return Err(ReviewRoundError::new(
                        ReviewRoundErrorCode::RoundIncomplete,
                        "Cannot aggregate findings before all required slots have valid retained results",
                    ));
                }
            }
        }

        if seen_slots != expected_slots {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::RoundIncomplete,
                "Cannot aggregate findings while required slots are missing",
            ));
        }

        let mut grouped: BTreeMap<
            String,
            (AggregatedReviewFinding, BTreeSet<ReviewFindingProvenance>),
        > = BTreeMap::new();

        for (slot_id, attempt_id) in retained_attempts {
            let Some(attempt) = active
                .ledger
                .attempts
                .iter()
                .find(|a| a.slot_id == slot_id && a.attempt_id == attempt_id)
            else {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::UnknownAttemptId,
                    "Retained attempt referenced by retention summary is missing from ledger",
                ));
            };
            if !matches!(attempt.status, ReviewAttemptStatus::Adopted { .. }) {
                return Err(ReviewRoundError::new(
                    ReviewRoundErrorCode::RoundIncomplete,
                    "Retained attempt is not in Adopted state",
                ));
            }
            let Some(findings) = active.attempt_findings.get(attempt_id) else {
                continue;
            };
            let provenance = ReviewFindingProvenance {
                slot_id: slot_id.to_string(),
                attempt_id: attempt_id.to_string(),
                provider: attempt.candidate.provider.clone(),
                account_id: attempt.candidate.account_id.clone(),
                model: attempt.candidate.model.clone(),
                effort: attempt.candidate.effort.clone(),
            };

            for finding in findings {
                let key = canonical_finding_key(finding);
                if let Some((agg, sources_set)) = grouped.get_mut(&key) {
                    if finding.severity > agg.severity {
                        agg.severity = finding.severity;
                    }
                    sources_set.insert(provenance.clone());
                } else {
                    let mut sources_set = BTreeSet::new();
                    sources_set.insert(provenance.clone());
                    grouped.insert(
                        key.clone(),
                        (
                            AggregatedReviewFinding {
                                canonical_key: key,
                                file_path: finding.file_path.clone(),
                                line: finding.line,
                                severity: finding.severity,
                                summary: finding.summary.clone(),
                                sources: Vec::new(),
                            },
                            sources_set,
                        ),
                    );
                }
            }
        }

        let mut results: Vec<AggregatedReviewFinding> = grouped
            .into_values()
            .map(|(mut agg, sources_set)| {
                agg.sources = sources_set.into_iter().collect();
                agg
            })
            .collect();

        results.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then_with(|| a.file_path.cmp(&b.file_path))
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.canonical_key.cmp(&b.canonical_key))
        });

        Ok(results)
    }

    pub fn evaluate_merge_gate(
        &self,
        input: &MergeGateEvaluationInput<'_>,
    ) -> Result<ReviewMergeGateDecision, ReviewRoundError> {
        let Some(active) = self.rounds.last() else {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::NoActiveRound,
                "No review round has been opened",
            ));
        };

        let retention =
            active
                .ledger
                .evaluate_round_retention_and_quorum(&RoundRetentionEvalInput {
                    current_target_sha: input.current_head_sha,
                    current_target_tree_hash: input.current_head_tree_hash,
                    current_owner_id: input.current_owner_id,
                    floor: self.floor,
                    min_approvals: self.min_approvals,
                    snapshots: input.snapshots,
                    now_ms: input.now_ms,
                    max_verification_age_ms: input.max_verification_age_ms,
                });

        let mut all_retained =
            !retention.slots.is_empty() && retention.slots.len() == self.policy.slots.len();
        let mut any_revoked = false;
        let mut any_unknown = false;
        let mut any_incomplete_or_failed = false;
        let mut has_terminal_failure = false;

        if !is_safe_review_owner_id(input.current_owner_id) {
            all_retained = false;
            any_unknown = true;
        } else if input.current_owner_id.trim() != self.owner_id.trim() {
            all_retained = false;
            any_revoked = true;
        }

        for entry in &retention.slots {
            match &entry.status {
                SlotRetentionStatus::Retained { .. } => {}
                SlotRetentionStatus::DroppedEntitlementRevoked { .. } => {
                    all_retained = false;
                    any_revoked = true;
                }
                SlotRetentionStatus::HeldVerificationUnknown { .. } => {
                    all_retained = false;
                    any_unknown = true;
                }
                SlotRetentionStatus::DroppedTargetChanged { .. } => {
                    all_retained = false;
                    any_incomplete_or_failed = true;
                }
                SlotRetentionStatus::NotAdopted { .. } => {
                    all_retained = false;
                    let latest_status = active
                        .ledger
                        .attempts
                        .iter()
                        .filter(|a| a.slot_id == entry.slot_id)
                        .max_by_key(|a| a.sequence)
                        .map(|a| a.status);
                    match latest_status {
                        Some(ReviewAttemptStatus::Invalidated { .. }) => {
                            any_revoked = true;
                        }
                        Some(ReviewAttemptStatus::Failed { .. }) => {
                            has_terminal_failure = true;
                            any_incomplete_or_failed = true;
                        }
                        Some(
                            ReviewAttemptStatus::HeldAtExecution { .. }
                            | ReviewAttemptStatus::HeldAtAdoption { .. },
                        ) => {
                            any_unknown = true;
                        }
                        None
                        | Some(
                            ReviewAttemptStatus::Queued
                            | ReviewAttemptStatus::Running
                            | ReviewAttemptStatus::Adopted { .. },
                        ) => {
                            any_incomplete_or_failed = true;
                        }
                    }
                }
            }
        }

        if !active.terminal_failures.is_empty() {
            let mut retained_slots = BTreeSet::new();
            for entry in &retention.slots {
                if matches!(entry.status, SlotRetentionStatus::Retained { .. }) {
                    retained_slots.insert(entry.slot_id.as_str());
                }
            }
            if active
                .terminal_failures
                .keys()
                .any(|slot_id| !retained_slots.contains(slot_id.as_str()))
            {
                all_retained = false;
                has_terminal_failure = true;
                any_incomplete_or_failed = true;
            }
        }

        let aggregated_findings = if all_retained
            && retention.target_matches
            && active.ledger.invalidated_reason.is_none()
        {
            self.aggregate_active_round_findings(&retention)?
        } else {
            Vec::new()
        };

        let round_cap_reached = is_review_round_cap_reached(active.round, self.policy.max_rounds);

        if active.ledger.invalidated_reason.is_some() {
            let reason = MergeBlockReason::RoundInvalidated;
            let next_action = if round_cap_reached {
                RoundNextAction::NeedsHuman { reason }
            } else {
                RoundNextAction::ReReviewOnNewCommit {
                    next_round: active.round + 1,
                    max_rounds: self.policy.max_rounds,
                }
            };
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: false,
                all_slots_settled: false,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if !retention.target_matches {
            let reason = MergeBlockReason::TargetHeadChanged;
            let next_action = if round_cap_reached {
                RoundNextAction::NeedsHuman { reason }
            } else {
                RoundNextAction::ReReviewOnNewCommit {
                    next_round: active.round + 1,
                    max_rounds: self.policy.max_rounds,
                }
            };
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: false,
                all_slots_settled: false,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if any_revoked {
            let reason = MergeBlockReason::EntitlementRevoked;
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: false,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action: RoundNextAction::NeedsHuman { reason },
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if any_unknown {
            let reason = MergeBlockReason::EntitlementVerificationUnknown;
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: false,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action: RoundNextAction::HoldForEntitlementRecheck,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if any_incomplete_or_failed || !all_retained {
            let reason = MergeBlockReason::RequiredSlotIncompleteOrFailed;
            let next_action = if has_terminal_failure {
                RoundNextAction::NeedsHuman { reason }
            } else {
                RoundNextAction::AwaitRemainingSlots
            };
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: false,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if retention.quorum.has_request_changes {
            let reason = MergeBlockReason::RequestChangesPresent;
            let next_action = if round_cap_reached {
                RoundNextAction::NeedsHuman { reason }
            } else {
                RoundNextAction::ReReviewOnNewCommit {
                    next_round: active.round + 1,
                    max_rounds: self.policy.max_rounds,
                }
            };
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: true,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        let has_blocking_or_major_findings = aggregated_findings.iter().any(|finding| {
            matches!(
                finding.severity,
                ReviewFindingSeverity::Blocking | ReviewFindingSeverity::Major
            )
        });
        if has_blocking_or_major_findings {
            let reason = MergeBlockReason::BlockingOrMajorFindingsPresent;
            let next_action = if round_cap_reached {
                RoundNextAction::NeedsHuman { reason }
            } else {
                RoundNextAction::ReReviewOnNewCommit {
                    next_round: active.round + 1,
                    max_rounds: self.policy.max_rounds,
                }
            };
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: true,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action,
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if !retention.quorum.approved {
            let reason = MergeBlockReason::QuorumNotMet;
            return Ok(ReviewMergeGateDecision {
                round: active.round,
                max_rounds: self.policy.max_rounds,
                effective_max_parallel: self.effective_max_parallel,
                target_matches: true,
                all_slots_settled: true,
                auto_merge: AutoMergeDecision::Blocked {
                    round: active.round,
                    reason,
                },
                next_action: RoundNextAction::NeedsHuman { reason },
                quorum: retention.quorum.clone(),
                retention,
                aggregated_findings,
            });
        }

        if !is_valid_review_max_rounds(self.policy.max_rounds)
            || !(1..=self.policy.max_rounds).contains(&active.round)
            || active.round != active.ledger.round_number
            || active.ledger.run_id != self.run_id
        {
            return Err(ReviewRoundError::new(
                ReviewRoundErrorCode::InvalidPolicy,
                "Active review round violates pinned max_rounds or run identity bounds",
            ));
        }

        Ok(ReviewMergeGateDecision {
            round: active.round,
            max_rounds: self.policy.max_rounds,
            effective_max_parallel: self.effective_max_parallel,
            target_matches: true,
            all_slots_settled: true,
            auto_merge: AutoMergeDecision::Allowed {
                round: active.round,
                approved_sha: active.ledger.target_sha.clone(),
                approved_tree_hash: active.ledger.target_tree_hash.clone(),
                distinct_approved_providers: retention.quorum.distinct_approved_providers,
                required_approvals: retention.quorum.required_approvals,
            },
            next_action: RoundNextAction::ReadyToMerge,
            quorum: retention.quorum.clone(),
            retention,
            aggregated_findings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_entitlement::{
        DEFAULT_ENTITLEMENT_MAX_AGE_MS, ReviewEntitlementStatus, ReviewPlanEligibility,
    };
    use crate::review_policy::{ReviewModelSupport, ReviewProviderSupport, ReviewSlot};
    use crate::review_quota::ReviewCandidateBillingMode;
    use alloc::vec;

    const T0: i64 = 1_765_000_000_000;
    const SHA_1: &str = "1111111111111111111111111111111111111111";
    const TREE_1: &str = "2222222222222222222222222222222222222222";
    const SHA_2: &str = "3333333333333333333333333333333333333333";
    const TREE_2: &str = "4444444444444444444444444444444444444444";
    const SHA_3: &str = "5555555555555555555555555555555555555555";
    const TREE_3: &str = "6666666666666666666666666666666666666666";
    const SHA_4: &str = "7777777777777777777777777777777777777777";
    const TREE_4: &str = "8888888888888888888888888888888888888888";

    fn sample_catalog() -> ReviewSupportCatalog {
        ReviewSupportCatalog {
            providers: vec![
                ReviewProviderSupport {
                    provider: "claude".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["claude-main".to_string(), "claude-alt".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "claude-opus-4.6".to_string(),
                        resolved_id: Some("claude-opus-4-6-20260401".to_string()),
                        efforts: Some(vec!["high".to_string(), "medium".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
                ReviewProviderSupport {
                    provider: "codex".to_string(),
                    usable: true,
                    unusable_reason: None,
                    supports_effort: true,
                    allowed_accounts: vec!["codex-main".to_string()],
                    models: vec![ReviewModelSupport {
                        id: "gpt-5.4".to_string(),
                        resolved_id: Some("gpt-5.4-20260301".to_string()),
                        efforts: Some(vec!["high".to_string(), "xhigh".to_string()]),
                    }],
                    enforce_model_catalog: true,
                },
            ],
            allow_agy_review: false,
            runner_parallel_cap: 4,
        }
    }

    fn candidate(
        provider: &str,
        account_id: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> ReviewCandidate {
        ReviewCandidate {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            model: model.map(ToString::to_string),
            effort: effort.map(ToString::to_string),
        }
    }

    fn active_snap(provider: &str, account_id: &str, epoch: u64) -> ReviewEntitlementSnapshot {
        ReviewEntitlementSnapshot {
            provider: provider.to_string(),
            account_id: account_id.to_string(),
            owner_id: "owner-1".to_string(),
            entitlement_epoch: epoch,
            billing_mode: ReviewCandidateBillingMode::Subscription,
            status: ReviewEntitlementStatus::Active {
                period_end_ms: Some(T0 + 86_400_000),
                period_end_invalid: false,
            },
            plan_eligibility: ReviewPlanEligibility::Allowed,
            observed_at_ms: Some(T0),
            stale: false,
        }
    }

    fn cross_provider_policy(max_rounds: u8, parallel: bool) -> ReviewPolicy {
        ReviewPolicy {
            revision: Some("rev-1".to_string()),
            parallel,
            max_rounds,
            slots: vec![
                ReviewSlot {
                    id: "slot-a".to_string(),
                    primary: candidate(
                        "claude",
                        "claude-main",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    backups: vec![],
                },
                ReviewSlot {
                    id: "slot-b".to_string(),
                    primary: candidate("codex", "codex-main", Some("gpt-5.4"), Some("high")),
                    backups: vec![],
                },
            ],
        }
    }

    #[test]
    fn execution_identity_check_enforces_provider_account_model_alias_effort_and_workspace_key() {
        let catalog = sample_catalog();
        let assigned = candidate(
            "claude",
            "claude-main",
            Some("claude-opus-4.6"),
            Some("high"),
        );
        let isolation = ReviewSlotIsolationKey {
            run_id: "run-1".to_string(),
            round: 1,
            slot_id: "slot-a".to_string(),
            attempt_id: "att-1".to_string(),
        };
        let valid_obs = ReviewObservedExecution {
            provider: "CLAUDE".to_string(),
            account_id: "claude-main".to_string(),
            model: Some("claude-opus-4-6-20260401".to_string()),
            model_resolved: Some("claude-opus-4-6-20260401".to_string()),
            effort: Some("HIGH".to_string()),
            worktree_key: isolation.canonical_workspace_key(),
        };
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &valid_obs, Some(&catalog)),
            Ok(())
        );

        let mut wrong_provider = valid_obs.clone();
        wrong_provider.provider = "codex".to_string();
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &wrong_provider, Some(&catalog)),
            Err(ExecutionMismatchReason::ProviderMismatch)
        );

        let mut wrong_account = valid_obs.clone();
        wrong_account.account_id = "claude-alt".to_string();
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &wrong_account, Some(&catalog)),
            Err(ExecutionMismatchReason::AccountMismatch)
        );

        let mut wrong_model = valid_obs.clone();
        wrong_model.model = Some("claude-sonnet-4".to_string());
        wrong_model.model_resolved = None;
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &wrong_model, Some(&catalog)),
            Err(ExecutionMismatchReason::ModelMismatch)
        );

        let mut missing_model = valid_obs.clone();
        missing_model.model = None;
        missing_model.model_resolved = None;
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &missing_model, Some(&catalog)),
            Err(ExecutionMismatchReason::ModelMismatch)
        );

        let mut wrong_effort = valid_obs.clone();
        wrong_effort.effort = Some("low".to_string());
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &wrong_effort, Some(&catalog)),
            Err(ExecutionMismatchReason::EffortMismatch)
        );

        let mut wrong_worktree = valid_obs;
        wrong_worktree.worktree_key = "review/run-1/claude".to_string();
        assert_eq!(
            verify_slot_execution_identity(&assigned, &isolation, &wrong_worktree, Some(&catalog)),
            Err(ExecutionMismatchReason::WorktreeKeyMismatch)
        );
    }

    #[test]
    fn parallel_aggregation_preserves_all_sources_only_after_all_slots_settle_and_blocks_changes() {
        let catalog = sample_catalog();
        let policy = cross_provider_policy(3, true);
        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-agg",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        assert_eq!(session.effective_max_parallel, 2);
        assert_eq!(
            session
                .open_round(&OpenReviewRoundInput {
                    round_id: "r-1",
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    now_ms: T0,
                })
                .unwrap(),
            1
        );

        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let (_, spec_a) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let spec_a = spec_a.unwrap();

        let (_, spec_b) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "b-1",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let spec_b = spec_b.unwrap();
        assert_ne!(spec_a.worktree_key, spec_b.worktree_key);

        session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-1",
                Some(&snap_b),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        let shared_finding_a = ReviewFinding {
            finding_key: Some("owner-bypass".to_string()),
            file_path: "src/policy.rs".to_string(),
            line: Some(42),
            severity: ReviewFindingSeverity::Major,
            summary: "Owner transfer check missing".to_string(),
        };
        let sub_a = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-a-1",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_a.worktree_key.clone(),
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::RequestChanges,
                findings: core::slice::from_ref(&shared_finding_a),
                snapshot: Some(&snap_a),
                now_ms: T0 + 100,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(sub_a, SlotSubmissionOutcome::Adopted { .. }));

        let mid_gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a.clone(), snap_b.clone()],
                now_ms: T0 + 110,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(!mid_gate.all_slots_settled);
        assert!(mid_gate.aggregated_findings.is_empty());
        assert_eq!(
            mid_gate.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
            }
        );

        let shared_finding_b = ReviewFinding {
            finding_key: Some("OWNER-BYPASS".to_string()),
            file_path: "src/policy.rs".to_string(),
            line: Some(42),
            severity: ReviewFindingSeverity::Blocking,
            summary: "Owner transfer check missing".to_string(),
        };
        let extra_finding_b = ReviewFinding {
            finding_key: None,
            file_path: "src/merge.rs".to_string(),
            line: Some(88),
            severity: ReviewFindingSeverity::Minor,
            summary: "Redundant clone".to_string(),
        };
        let sub_b = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-b-1",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "codex-main".to_string(),
                    model: Some("gpt-5.4-20260301".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_b.worktree_key.clone(),
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[shared_finding_b, extra_finding_b],
                snapshot: Some(&snap_b),
                now_ms: T0 + 120,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(sub_b, SlotSubmissionOutcome::Adopted { .. }));

        let dup_b = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-b-1",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "codex-main".to_string(),
                    model: Some("gpt-5.4-20260301".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_b.worktree_key.clone(),
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 130,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            dup_b,
            SlotSubmissionOutcome::DuplicateDelivery {
                attempt_id: "b-1".to_string(),
            }
        );

        let full_gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a, snap_b],
                now_ms: T0 + 140,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(full_gate.all_slots_settled);
        assert_eq!(
            full_gate.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequestChangesPresent,
            }
        );
        assert_eq!(
            full_gate.next_action,
            RoundNextAction::ReReviewOnNewCommit {
                next_round: 2,
                max_rounds: 3,
            }
        );
        assert_eq!(full_gate.aggregated_findings.len(), 2);
        assert_eq!(
            full_gate.aggregated_findings[0].severity,
            ReviewFindingSeverity::Blocking
        );
        assert_eq!(full_gate.aggregated_findings[0].sources.len(), 2);
        assert_eq!(
            full_gate.aggregated_findings[0].sources[0].slot_id,
            "slot-a"
        );
        assert_eq!(
            full_gate.aggregated_findings[0].sources[1].slot_id,
            "slot-b"
        );
    }

    #[test]
    fn round_cap_boundaries_one_two_three_require_new_sha_and_escalate_to_needs_human() {
        let catalog = sample_catalog();
        let shas = [(SHA_1, TREE_1), (SHA_2, TREE_2), (SHA_3, TREE_3)];
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        for max_rounds in 1u8..=3u8 {
            let policy = cross_provider_policy(max_rounds, true);
            let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
                run_id: "run-cap",
                owner_id: "owner-1",
                policy: &policy,
                catalog: &catalog,
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
            })
            .unwrap();

            for r in 1u8..=max_rounds {
                let (sha, tree) = shas[usize::from(r - 1)];
                let round_id = format!("round-{r}");
                assert_eq!(
                    session
                        .open_round(&OpenReviewRoundInput {
                            round_id: &round_id,
                            target_sha: sha,
                            target_tree_hash: tree,
                            now_ms: T0 + i64::from(r) * 100,
                        })
                        .unwrap(),
                    r
                );

                let a_id = format!("a-{r}");
                let b_id = format!("b-{r}");
                let (_, spec_a) = session
                    .queue_slot_attempt(&QueueRoundSlotInput {
                        slot_id: "slot-a",
                        attempt_id: &a_id,
                        candidate: &policy.slots[0].primary,
                        catalog: Some(&catalog),
                        expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                        snapshot: Some(&snap_a),
                        now_ms: T0 + i64::from(r) * 100,
                        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    })
                    .unwrap();
                let (_, spec_b) = session
                    .queue_slot_attempt(&QueueRoundSlotInput {
                        slot_id: "slot-b",
                        attempt_id: &b_id,
                        candidate: &policy.slots[1].primary,
                        catalog: Some(&catalog),
                        expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                        snapshot: Some(&snap_b),
                        now_ms: T0 + i64::from(r) * 100,
                        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    })
                    .unwrap();

                session
                    .begin_slot_attempt_execution(
                        "slot-a",
                        &a_id,
                        Some(&snap_a),
                        T0 + i64::from(r) * 100 + 10,
                        DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    )
                    .unwrap();
                session
                    .begin_slot_attempt_execution(
                        "slot-b",
                        &b_id,
                        Some(&snap_b),
                        T0 + i64::from(r) * 100 + 10,
                        DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    )
                    .unwrap();

                let del_a = format!("del-a-{r}");
                let del_b = format!("del-b-{r}");
                session
                    .submit_slot_result(&SubmitSlotResultInput {
                        delivery_id: &del_a,
                        slot_id: "slot-a",
                        attempt_id: &a_id,
                        observed_execution: &ReviewObservedExecution {
                            provider: "claude".to_string(),
                            account_id: "claude-main".to_string(),
                            model: Some("claude-opus-4.6".to_string()),
                            model_resolved: None,
                            effort: Some("high".to_string()),
                            worktree_key: spec_a.unwrap().worktree_key,
                        },
                        catalog: Some(&catalog),
                        target_sha: sha,
                        target_tree_hash: tree,
                        outcome: SlotReviewOutcome::RequestChanges,
                        findings: &[],
                        snapshot: Some(&snap_a),
                        now_ms: T0 + i64::from(r) * 100 + 20,
                        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    })
                    .unwrap();
                session
                    .submit_slot_result(&SubmitSlotResultInput {
                        delivery_id: &del_b,
                        slot_id: "slot-b",
                        attempt_id: &b_id,
                        observed_execution: &ReviewObservedExecution {
                            provider: "codex".to_string(),
                            account_id: "codex-main".to_string(),
                            model: Some("gpt-5.4".to_string()),
                            model_resolved: None,
                            effort: Some("high".to_string()),
                            worktree_key: spec_b.unwrap().worktree_key,
                        },
                        catalog: Some(&catalog),
                        target_sha: sha,
                        target_tree_hash: tree,
                        outcome: SlotReviewOutcome::Approve,
                        findings: &[],
                        snapshot: Some(&snap_b),
                        now_ms: T0 + i64::from(r) * 100 + 20,
                        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    })
                    .unwrap();

                let gate = session
                    .evaluate_merge_gate(&MergeGateEvaluationInput {
                        current_head_sha: sha,
                        current_head_tree_hash: tree,
                        current_owner_id: "owner-1",
                        snapshots: &[snap_a.clone(), snap_b.clone()],
                        now_ms: T0 + i64::from(r) * 100 + 30,
                        max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                    })
                    .unwrap();

                if r < max_rounds {
                    assert_eq!(
                        gate.next_action,
                        RoundNextAction::ReReviewOnNewCommit {
                            next_round: r + 1,
                            max_rounds,
                        }
                    );
                    let same_sha_err = session
                        .open_round(&OpenReviewRoundInput {
                            round_id: "dup-sha",
                            target_sha: sha,
                            target_tree_hash: tree,
                            now_ms: T0 + i64::from(r) * 100 + 40,
                        })
                        .unwrap_err();
                    assert_eq!(
                        same_sha_err.code,
                        ReviewRoundErrorCode::UnchangedTargetAfterRequestChanges
                    );
                } else {
                    assert_eq!(
                        gate.next_action,
                        RoundNextAction::NeedsHuman {
                            reason: MergeBlockReason::RequestChangesPresent,
                        }
                    );
                    assert!(!session.can_open_next_round());
                    let cap_err = session
                        .open_round(&OpenReviewRoundInput {
                            round_id: "round-overflow",
                            target_sha: SHA_4,
                            target_tree_hash: TREE_4,
                            now_ms: T0 + 999,
                        })
                        .unwrap_err();
                    assert_eq!(cap_err.code, ReviewRoundErrorCode::RoundCapReached);
                }
            }
        }
    }

    #[test]
    fn same_provider_two_accounts_counts_as_one_approval_and_blocks_cross_provider_auto_merge() {
        let catalog = sample_catalog();
        let policy = ReviewPolicy {
            revision: Some("rev-same-prov".to_string()),
            parallel: true,
            max_rounds: 3,
            slots: vec![
                ReviewSlot {
                    id: "slot-1".to_string(),
                    primary: candidate(
                        "claude",
                        "claude-main",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    backups: vec![],
                },
                ReviewSlot {
                    id: "slot-2".to_string(),
                    primary: candidate(
                        "claude",
                        "claude-alt",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    backups: vec![],
                },
            ],
        };
        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-same-prov",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let snap_1 = active_snap("claude", "claude-main", 1);
        let snap_2 = active_snap("claude", "claude-alt", 2);

        let (_, spec_1) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-1",
                attempt_id: "att-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, spec_2) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-2",
                attempt_id: "att-2",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_2),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        session
            .begin_slot_attempt_execution(
                "slot-1",
                "att-1",
                Some(&snap_1),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-2",
                "att-2",
                Some(&snap_2),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-1",
                slot_id: "slot-1",
                attempt_id: "att-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_1.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_1),
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-2",
                slot_id: "slot-2",
                attempt_id: "att-2",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-alt".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_2.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_2),
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_1, snap_2],
                now_ms: T0 + 60,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(gate.quorum.distinct_approved_providers, 1);
        assert_eq!(gate.quorum.required_approvals, 2);
        assert!(!gate.quorum.approved);
        assert_eq!(
            gate.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::QuorumNotMet,
            }
        );
    }

    #[test]
    fn failure_unavailable_and_last_second_commit_never_convert_to_approval() {
        let catalog = sample_catalog();
        let policy = cross_provider_policy(3, true);
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-fail",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let (_, spec_a) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, spec_b) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "b-1",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-1",
                Some(&snap_b),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        let sub_a = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "da-1",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_a.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(sub_a, SlotSubmissionOutcome::Adopted { .. }));

        let sub_b = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "db-1",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "codex-main".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_b.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Unavailable,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 60,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            sub_b,
            SlotSubmissionOutcome::RecordedNonApprovalOutcome {
                attempt_id: "b-1".to_string(),
                outcome: SlotReviewOutcome::Unavailable,
            }
        );

        let gate_unavail = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a.clone(), snap_b.clone()],
                now_ms: T0 + 70,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_unavail.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
            }
        );

        let gate_drift = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_2,
                current_head_tree_hash: TREE_2,
                current_owner_id: "owner-1",
                snapshots: &[snap_a, snap_b],
                now_ms: T0 + 80,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_drift.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::TargetHeadChanged,
            }
        );
    }

    #[test]
    fn new_round_invalidates_prior_round_enforces_pinned_candidates_and_allows_cross_provider_merge()
     {
        let catalog = sample_catalog();
        let mut policy = cross_provider_policy(3, false);
        policy.slots[0].backups.push(candidate(
            "claude",
            "claude-alt",
            Some("claude-opus-4.6"),
            Some("high"),
        ));

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-seq-ok",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        assert_eq!(session.effective_max_parallel, 1);

        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let unpinned = candidate("codex", "codex-main", Some("gpt-5.4"), Some("high"));
        let err_unauth = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "bad-unauth",
                candidate: &unpinned,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 5,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap_err();
        assert_eq!(err_unauth.code, ReviewRoundErrorCode::UnauthorizedCandidate);

        let (_, spec_a1) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(spec_a1.is_some());

        let err_reuse = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1-reuse",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 15,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap_err();
        assert_eq!(
            err_reuse.code,
            ReviewRoundErrorCode::CandidateAlreadyUsedInRound
        );

        assert_eq!(
            session
                .open_round(&OpenReviewRoundInput {
                    round_id: "r-2",
                    target_sha: SHA_2,
                    target_tree_hash: TREE_2,
                    now_ms: T0 + 100,
                })
                .unwrap(),
            2
        );
        assert!(session.rounds[0].ledger.invalidated_reason.is_some());
        assert!(matches!(
            session.rounds[0].ledger.attempts[0].status,
            ReviewAttemptStatus::Invalidated { .. }
        ));

        let (_, spec_a2) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-2",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 110,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, spec_b2) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "b-2",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 110,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-2",
                Some(&snap_a),
                T0 + 120,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        let cap_err = session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-2",
                Some(&snap_b),
                T0 + 120,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap_err();
        assert_eq!(
            cap_err.code,
            ReviewRoundErrorCode::ParallelConcurrencyCapReached
        );
        assert_eq!(
            session.rounds[1].ledger.attempts[1].status,
            ReviewAttemptStatus::Queued
        );

        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-a2",
                slot_id: "slot-a",
                attempt_id: "a-2",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4-6-20260401".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_a2.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_2,
                target_tree_hash: TREE_2,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 150,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-2",
                Some(&snap_b),
                T0 + 155,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-b2",
                slot_id: "slot-b",
                attempt_id: "b-2",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "codex-main".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_b2.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_2,
                target_tree_hash: TREE_2,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 160,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_2,
                current_head_tree_hash: TREE_2,
                current_owner_id: "owner-1",
                snapshots: &[snap_a, snap_b],
                now_ms: T0 + 160,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate.auto_merge,
            AutoMergeDecision::Allowed {
                round: 2,
                approved_sha: SHA_2.to_string(),
                approved_tree_hash: TREE_2.to_string(),
                distinct_approved_providers: 2,
                required_approvals: 2,
            }
        );
        assert_eq!(gate.next_action, RoundNextAction::ReadyToMerge);
    }

    #[test]
    fn blocking_or_major_findings_block_auto_merge_even_when_all_slots_approve() {
        let catalog = sample_catalog();
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let cases = [
            (3u8, ReviewFindingSeverity::Blocking, false),
            (1u8, ReviewFindingSeverity::Blocking, true),
            (3u8, ReviewFindingSeverity::Major, false),
            (1u8, ReviewFindingSeverity::Major, true),
            (3u8, ReviewFindingSeverity::Minor, false),
            (3u8, ReviewFindingSeverity::Info, false),
        ];

        for (idx, (max_rounds, severity, at_cap)) in cases.into_iter().enumerate() {
            let policy = cross_provider_policy(max_rounds, true);
            let run_id = format!("run-sev-{idx}");
            let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
                run_id: &run_id,
                owner_id: "owner-1",
                policy: &policy,
                catalog: &catalog,
                floor: ReviewFloor::CrossProvider,
                min_approvals: 2,
            })
            .unwrap();
            session
                .open_round(&OpenReviewRoundInput {
                    round_id: "r-1",
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    now_ms: T0,
                })
                .unwrap();

            let (_, spec_a) = session
                .queue_slot_attempt(&QueueRoundSlotInput {
                    slot_id: "slot-a",
                    attempt_id: "a-1",
                    candidate: &policy.slots[0].primary,
                    catalog: Some(&catalog),
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_a),
                    now_ms: T0 + 10,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();
            let (_, spec_b) = session
                .queue_slot_attempt(&QueueRoundSlotInput {
                    slot_id: "slot-b",
                    attempt_id: "b-1",
                    candidate: &policy.slots[1].primary,
                    catalog: Some(&catalog),
                    expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                    snapshot: Some(&snap_b),
                    now_ms: T0 + 10,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();
            session
                .begin_slot_attempt_execution(
                    "slot-a",
                    "a-1",
                    Some(&snap_a),
                    T0 + 20,
                    DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                )
                .unwrap();
            session
                .begin_slot_attempt_execution(
                    "slot-b",
                    "b-1",
                    Some(&snap_b),
                    T0 + 20,
                    DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                )
                .unwrap();

            let finding = ReviewFinding {
                finding_key: Some("sev-check".to_string()),
                file_path: "src/review.rs".to_string(),
                line: Some(12),
                severity,
                summary: "Severity gate check".to_string(),
            };
            session
                .submit_slot_result(&SubmitSlotResultInput {
                    delivery_id: "da-1",
                    slot_id: "slot-a",
                    attempt_id: "a-1",
                    observed_execution: &ReviewObservedExecution {
                        provider: "claude".to_string(),
                        account_id: "claude-main".to_string(),
                        model: Some("claude-opus-4.6".to_string()),
                        model_resolved: None,
                        effort: Some("high".to_string()),
                        worktree_key: spec_a.unwrap().worktree_key,
                    },
                    catalog: Some(&catalog),
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    outcome: SlotReviewOutcome::Approve,
                    findings: core::slice::from_ref(&finding),
                    snapshot: Some(&snap_a),
                    now_ms: T0 + 30,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();
            session
                .submit_slot_result(&SubmitSlotResultInput {
                    delivery_id: "db-1",
                    slot_id: "slot-b",
                    attempt_id: "b-1",
                    observed_execution: &ReviewObservedExecution {
                        provider: "codex".to_string(),
                        account_id: "codex-main".to_string(),
                        model: Some("gpt-5.4".to_string()),
                        model_resolved: None,
                        effort: Some("high".to_string()),
                        worktree_key: spec_b.unwrap().worktree_key,
                    },
                    catalog: Some(&catalog),
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    outcome: SlotReviewOutcome::Approve,
                    findings: &[],
                    snapshot: Some(&snap_b),
                    now_ms: T0 + 30,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();

            let gate = session
                .evaluate_merge_gate(&MergeGateEvaluationInput {
                    current_head_sha: SHA_1,
                    current_head_tree_hash: TREE_1,
                    current_owner_id: "owner-1",
                    snapshots: &[snap_a.clone(), snap_b.clone()],
                    now_ms: T0 + 40,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();

            match severity {
                ReviewFindingSeverity::Blocking | ReviewFindingSeverity::Major => {
                    assert_eq!(
                        gate.auto_merge,
                        AutoMergeDecision::Blocked {
                            round: 1,
                            reason: MergeBlockReason::BlockingOrMajorFindingsPresent,
                        }
                    );
                    if at_cap {
                        assert_eq!(
                            gate.next_action,
                            RoundNextAction::NeedsHuman {
                                reason: MergeBlockReason::BlockingOrMajorFindingsPresent,
                            }
                        );
                    } else {
                        assert_eq!(
                            gate.next_action,
                            RoundNextAction::ReReviewOnNewCommit {
                                next_round: 2,
                                max_rounds,
                            }
                        );
                    }
                }
                ReviewFindingSeverity::Minor | ReviewFindingSeverity::Info => {
                    assert!(matches!(gate.auto_merge, AutoMergeDecision::Allowed { .. }));
                    assert_eq!(gate.next_action, RoundNextAction::ReadyToMerge);
                }
            }
        }
    }

    #[test]
    fn submit_slot_result_enforces_attempt_lifecycle_state_machine_fail_closed() {
        let catalog = sample_catalog();
        let policy = cross_provider_policy(3, true);
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-lifecycle",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let (_, spec_a) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let spec_a = spec_a.unwrap();
        let (_, spec_b) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "b-1",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let spec_b = spec_b.unwrap();

        let obs_a = ReviewObservedExecution {
            provider: "claude".to_string(),
            account_id: "claude-main".to_string(),
            model: Some("claude-opus-4.6".to_string()),
            model_resolved: None,
            effort: Some("high".to_string()),
            worktree_key: spec_a.worktree_key.clone(),
        };
        let obs_b = ReviewObservedExecution {
            provider: "codex".to_string(),
            account_id: "codex-main".to_string(),
            model: Some("gpt-5.4".to_string()),
            model_resolved: None,
            effort: Some("high".to_string()),
            worktree_key: spec_b.worktree_key.clone(),
        };

        let on_queued = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-queued",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &obs_a,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 15,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            on_queued,
            SlotSubmissionOutcome::Rejected {
                attempt_id: "a-1".to_string(),
                reason: ReviewAdoptionRejection::AttemptNotRunning,
            }
        );
        assert_eq!(
            session.rounds[0].ledger.attempts[0].status,
            ReviewAttemptStatus::Queued
        );
        assert!(session.rounds[0].terminal_failures.is_empty());

        let held_exec = session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                None,
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        assert!(matches!(
            held_exec,
            ReviewAttemptTransition::HeldUnknown { .. }
        ));

        let on_held_exec = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-held-exec",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &obs_a,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 25,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            on_held_exec,
            SlotSubmissionOutcome::Rejected {
                attempt_id: "a-1".to_string(),
                reason: ReviewAdoptionRejection::AttemptNotRunning,
            }
        );

        session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 30,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-1",
                Some(&snap_b),
                T0 + 30,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        for invalid_outcome in [
            SlotReviewOutcome::Pending,
            SlotReviewOutcome::Running,
            SlotReviewOutcome::Invalidated,
        ] {
            let res = session
                .submit_slot_result(&SubmitSlotResultInput {
                    delivery_id: "del-invalid-out",
                    slot_id: "slot-a",
                    attempt_id: "a-1",
                    observed_execution: &obs_a,
                    catalog: Some(&catalog),
                    target_sha: SHA_1,
                    target_tree_hash: TREE_1,
                    outcome: invalid_outcome,
                    findings: &[],
                    snapshot: Some(&snap_a),
                    now_ms: T0 + 35,
                    max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
                })
                .unwrap();
            assert_eq!(
                res,
                SlotSubmissionOutcome::Rejected {
                    attempt_id: "a-1".to_string(),
                    reason: ReviewAdoptionRejection::InvalidDeliveryOutcome,
                }
            );
            assert_eq!(
                session.rounds[0].ledger.attempts[0].status,
                ReviewAttemptStatus::Running
            );
            assert!(session.rounds[0].terminal_failures.is_empty());
        }

        let held_adopt = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-a-held",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &obs_a,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: None,
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(
            held_adopt,
            SlotSubmissionOutcome::HeldForVerification { .. }
        ));

        let conflict = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-a-swap",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &obs_a,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::RequestChanges,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 45,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            conflict,
            SlotSubmissionOutcome::Rejected {
                attempt_id: "a-1".to_string(),
                reason: ReviewAdoptionRejection::OutcomeConflictOnRecheck,
            }
        );

        let failed_b = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-b-fail",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &obs_b,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Unavailable,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            failed_b,
            SlotSubmissionOutcome::RecordedNonApprovalOutcome {
                attempt_id: "b-1".to_string(),
                outcome: SlotReviewOutcome::Unavailable,
            }
        );

        let after_failed = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-b-late-approve",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &obs_b,
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 99,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            after_failed,
            SlotSubmissionOutcome::Rejected {
                attempt_id: "b-1".to_string(),
                reason: ReviewAdoptionRejection::AttemptAlreadyFinalized,
            }
        );
        assert_eq!(
            session.rounds[0].ledger.attempts[1].status,
            ReviewAttemptStatus::Failed {
                outcome: SlotReviewOutcome::Unavailable,
                failed_at_ms: T0 + 50,
            }
        );
    }

    #[test]
    fn merge_gate_derives_invalidated_failed_and_held_states_from_ledger_ssot() {
        let catalog = sample_catalog();
        let policy = cross_provider_policy(3, true);
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let mut revoked_snap = snap_a.clone();
        revoked_snap.status = ReviewEntitlementStatus::Revoked {
            reason: crate::review_entitlement::ReviewEntitlementRevocationReason::LoggedOut,
        };

        let mut s_inv = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-ssot-inv",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        s_inv
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();
        s_inv
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&revoked_snap),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let gate_inv = s_inv
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[revoked_snap, snap_b.clone()],
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_inv.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::EntitlementRevoked,
            }
        );
        assert_eq!(
            gate_inv.next_action,
            RoundNextAction::NeedsHuman {
                reason: MergeBlockReason::EntitlementRevoked,
            }
        );

        let mut s_fail = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-ssot-fail",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        s_fail
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();
        let (_, spec_a) = s_fail
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        s_fail
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        s_fail
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-fail",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_a.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Failed,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        s_fail.rounds[0].terminal_failures.clear();
        let gate_fail = s_fail
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a.clone(), snap_b.clone()],
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_fail.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
            }
        );
        assert_eq!(
            gate_fail.next_action,
            RoundNextAction::NeedsHuman {
                reason: MergeBlockReason::RequiredSlotIncompleteOrFailed,
            }
        );

        let mut s_held = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-ssot-held",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        s_held
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();
        let (_, spec_h) = s_held
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        s_held
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                None,
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        let gate_held_exec = s_held
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a.clone(), snap_b.clone()],
                now_ms: T0 + 25,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_held_exec.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::EntitlementVerificationUnknown,
            }
        );
        assert_eq!(
            gate_held_exec.next_action,
            RoundNextAction::HoldForEntitlementRecheck
        );

        s_held
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 30,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        s_held
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "d-held-adopt",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_h.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: None,
                now_ms: T0 + 35,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let gate_held_adopt = s_held
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a, snap_b],
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert_eq!(
            gate_held_adopt.auto_merge,
            AutoMergeDecision::Blocked {
                round: 1,
                reason: MergeBlockReason::EntitlementVerificationUnknown,
            }
        );
        assert_eq!(
            gate_held_adopt.next_action,
            RoundNextAction::HoldForEntitlementRecheck
        );
    }

    #[test]
    fn identity_canonicalization_shared_resolved_alias_duplicate_reuse_and_monotonic_backup_order()
    {
        let mut catalog = sample_catalog();
        catalog.providers[0]
            .allowed_accounts
            .push("default".to_string());
        catalog.providers[0]
            .allowed_accounts
            .push("claude-backup-2".to_string());
        catalog.providers[0]
            .models
            .push(crate::review_policy::ReviewModelSupport {
                id: "claude-opus-latest".to_string(),
                resolved_id: Some("claude-opus-4-6-20260401".to_string()),
                efforts: Some(vec!["high".to_string(), "medium".to_string()]),
            });

        let assigned_default =
            candidate("claude", "default", Some("claude-opus-4.6"), Some("high"));
        let isolation = ReviewSlotIsolationKey {
            run_id: "run-alias".to_string(),
            round: 1,
            slot_id: "slot-a".to_string(),
            attempt_id: "a-1".to_string(),
        };
        let observed_shared_alias = ReviewObservedExecution {
            provider: "claude".to_string(),
            account_id: "default:claude".to_string(),
            model: Some("claude-opus-latest".to_string()),
            model_resolved: None,
            effort: Some("HIGH".to_string()),
            worktree_key: isolation.canonical_workspace_key(),
        };
        assert_eq!(
            verify_slot_execution_identity(
                &assigned_default,
                &isolation,
                &observed_shared_alias,
                Some(&catalog),
            ),
            Ok(())
        );

        let policy = ReviewPolicy {
            revision: Some("rev-order".to_string()),
            parallel: false,
            max_rounds: 3,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: candidate("claude", "default", Some("claude-opus-4.6"), Some("high")),
                backups: vec![
                    candidate(
                        "claude",
                        "claude-alt",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    candidate(
                        "claude",
                        "claude-backup-2",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                ],
            }],
        };

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-order",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::Single,
            min_approvals: 1,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let snap_def = active_snap("claude", "default", 1);
        let snap_alt = active_snap("claude", "claude-alt", 2);
        let snap_b2 = active_snap("claude", "claude-backup-2", 3);

        let primary_variant = candidate(
            "CLAUDE",
            "default:claude",
            Some("claude-opus-latest"),
            Some("HIGH"),
        );
        session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &primary_variant,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_def),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let dup_alias_err = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-dup",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_def),
                now_ms: T0 + 15,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap_err();
        assert_eq!(
            dup_alias_err.code,
            ReviewRoundErrorCode::CandidateAlreadyUsedInRound
        );

        session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-b2",
                candidate: &policy.slots[0].backups[1],
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b2),
                now_ms: T0 + 20,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let backward_err = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-b0-backward",
                candidate: &policy.slots[0].backups[0],
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_alt),
                now_ms: T0 + 25,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap_err();
        assert_eq!(
            backward_err.code,
            ReviewRoundErrorCode::CandidateOutOfPinnedOrder
        );
    }

    #[test]
    fn aggregate_findings_validation_atomic_open_round_and_allowed_bounds_check() {
        let catalog = sample_catalog();
        let policy = cross_provider_policy(3, true);
        let snap_a = active_snap("claude", "claude-main", 1);
        let snap_b = active_snap("codex", "codex-main", 2);

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-minor",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let (_, spec_a) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "a-1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, spec_b) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "b-1",
                candidate: &policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_b),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-a",
                "a-1",
                Some(&snap_a),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .begin_slot_attempt_execution(
                "slot-b",
                "b-1",
                Some(&snap_b),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "da-1",
                slot_id: "slot-a",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_a.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "db-1",
                slot_id: "slot-b",
                attempt_id: "b-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "codex".to_string(),
                    account_id: "codex-main".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_b.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_b),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let valid_gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a.clone(), snap_b.clone()],
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let mut wrong_run_ret = valid_gate.retention.clone();
        wrong_run_ret.run_id = "other-run".to_string();
        assert_eq!(
            session
                .aggregate_active_round_findings(&wrong_run_ret)
                .unwrap_err()
                .code,
            ReviewRoundErrorCode::RoundIncomplete
        );

        let mut ghost_attempt_ret = valid_gate.retention;
        ghost_attempt_ret.slots[0].status = SlotRetentionStatus::Retained {
            attempt_id: "ghost-attempt".to_string(),
            outcome: SlotReviewOutcome::Approve,
        };
        assert_eq!(
            session
                .aggregate_active_round_findings(&ghost_attempt_ret)
                .unwrap_err()
                .code,
            ReviewRoundErrorCode::UnknownAttemptId
        );

        let mut tampered_atomic = session.clone();
        tampered_atomic.owner_id = "invalid owner with spaces".to_string();
        let atomic_err = tampered_atomic
            .open_round(&OpenReviewRoundInput {
                round_id: "r-2",
                target_sha: SHA_2,
                target_tree_hash: TREE_2,
                now_ms: T0 + 100,
            })
            .unwrap_err();
        assert_eq!(atomic_err.code, ReviewRoundErrorCode::LedgerError);
        assert!(
            tampered_atomic.rounds[0]
                .ledger
                .invalidated_reason
                .is_none()
        );

        let mut tampered_bounds = session;
        tampered_bounds.policy.max_rounds = 99;
        let bounds_err = tampered_bounds
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: &[snap_a, snap_b],
                now_ms: T0 + 50,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap_err();
        assert_eq!(bounds_err.code, ReviewRoundErrorCode::InvalidPolicy);
    }

    #[test]
    fn colon_runtime_ids_roundtrip_execution_identity_and_worktree_key_rejects_traversal() {
        let catalog = sample_catalog();
        let policy = ReviewPolicy {
            revision: Some("rev-colon".to_string()),
            parallel: false,
            max_rounds: 2,
            slots: vec![ReviewSlot {
                id: "slot-a".to_string(),
                primary: candidate(
                    "claude",
                    "claude-main",
                    Some("claude-opus-4.6"),
                    Some("high"),
                ),
                backups: vec![],
            }],
        };
        let snap_a = active_snap("claude", "claude-main", 1);

        let mut session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run:proj:1",
            owner_id: "owner-1",
            policy: &policy,
            catalog: &catalog,
            floor: ReviewFloor::Single,
            min_approvals: 1,
        })
        .unwrap();
        session
            .open_round(&OpenReviewRoundInput {
                round_id: "round:1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let (_, spec) = session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "att:slot-a:1",
                candidate: &policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_a),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let spec = spec.unwrap();
        assert_eq!(
            spec.worktree_key,
            "review/run:proj:1/r1/slot-a/att:slot-a:1"
        );
        assert!(is_safe_review_worktree_key(&spec.worktree_key));

        session
            .begin_slot_attempt_execution(
                "slot-a",
                "att:slot-a:1",
                Some(&snap_a),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        let sub = session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del:slot-a:1",
                slot_id: "slot-a",
                attempt_id: "att:slot-a:1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec.worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_a),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(sub, SlotSubmissionOutcome::Adopted { .. }));

        let gate = session
            .evaluate_merge_gate(&MergeGateEvaluationInput {
                current_head_sha: SHA_1,
                current_head_tree_hash: TREE_1,
                current_owner_id: "owner-1",
                snapshots: core::slice::from_ref(&snap_a),
                now_ms: T0 + 40,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        assert!(matches!(gate.auto_merge, AutoMergeDecision::Allowed { .. }));

        for bad_key in [
            "",
            "../etc/passwd",
            "review/run/r1/slot/a..b",
            "/review/run/r1/slot/a",
            "review/run/r1/slot/a/",
            "review//r1/slot/a",
            "review/run r1/slot/a",
            "review/run/r1/slot/a\0",
            "review/run\\r1/slot/a",
            "review/:leading/r1/slot/a",
        ] {
            assert!(
                !is_safe_review_worktree_key(bad_key),
                "expected unsafe worktree key to be rejected: {bad_key:?}"
            );
        }

        let mut dotdot_slot_policy = policy;
        dotdot_slot_policy.slots[0].id = "slot..a".to_string();
        let dotdot_err = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-dotdot",
            owner_id: "owner-1",
            policy: &dotdot_slot_policy,
            catalog: &catalog,
            floor: ReviewFloor::Single,
            min_approvals: 1,
        })
        .unwrap_err();
        assert_eq!(dotdot_err.code, ReviewRoundErrorCode::InvalidPolicy);
    }

    #[test]
    fn begin_slot_attempt_execution_enforces_parallel_concurrency_cap_fail_closed() {
        let mut catalog = sample_catalog();
        catalog.runner_parallel_cap = 2;
        let snap_c1 = active_snap("claude", "claude-main", 1);
        let snap_c2 = active_snap("claude", "claude-alt", 2);
        let snap_x1 = active_snap("codex", "codex-main", 3);

        let three_slot_policy = ReviewPolicy {
            revision: Some("rev-par-cap".to_string()),
            parallel: true,
            max_rounds: 3,
            slots: vec![
                ReviewSlot {
                    id: "slot-1".to_string(),
                    primary: candidate(
                        "claude",
                        "claude-main",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    backups: vec![],
                },
                ReviewSlot {
                    id: "slot-2".to_string(),
                    primary: candidate("codex", "codex-main", Some("gpt-5.4"), Some("high")),
                    backups: vec![],
                },
                ReviewSlot {
                    id: "slot-3".to_string(),
                    primary: candidate(
                        "claude",
                        "claude-alt",
                        Some("claude-opus-4.6"),
                        Some("high"),
                    ),
                    backups: vec![],
                },
            ],
        };

        let mut par_session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-par-cap",
            owner_id: "owner-1",
            policy: &three_slot_policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        assert_eq!(par_session.effective_max_parallel, 2);
        par_session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();

        let (_, spec_1) = par_session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-1",
                attempt_id: "a-1",
                candidate: &three_slot_policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_c1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, _spec_2) = par_session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-2",
                attempt_id: "a-2",
                candidate: &three_slot_policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_x1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        let (_, _spec_3) = par_session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-3",
                attempt_id: "a-3",
                candidate: &three_slot_policy.slots[2].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_c2),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        par_session
            .begin_slot_attempt_execution(
                "slot-1",
                "a-1",
                Some(&snap_c1),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        par_session
            .begin_slot_attempt_execution(
                "slot-2",
                "a-2",
                Some(&snap_x1),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();

        let third_err = par_session
            .begin_slot_attempt_execution(
                "slot-3",
                "a-3",
                Some(&snap_c2),
                T0 + 25,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap_err();
        assert_eq!(
            third_err.code,
            ReviewRoundErrorCode::ParallelConcurrencyCapReached
        );
        assert_eq!(
            par_session.rounds[0].ledger.attempts[2].status,
            ReviewAttemptStatus::Queued
        );

        par_session
            .submit_slot_result(&SubmitSlotResultInput {
                delivery_id: "del-1",
                slot_id: "slot-1",
                attempt_id: "a-1",
                observed_execution: &ReviewObservedExecution {
                    provider: "claude".to_string(),
                    account_id: "claude-main".to_string(),
                    model: Some("claude-opus-4.6".to_string()),
                    model_resolved: None,
                    effort: Some("high".to_string()),
                    worktree_key: spec_1.unwrap().worktree_key,
                },
                catalog: Some(&catalog),
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                outcome: SlotReviewOutcome::Approve,
                findings: &[],
                snapshot: Some(&snap_c1),
                now_ms: T0 + 30,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let started_third = par_session
            .begin_slot_attempt_execution(
                "slot-3",
                "a-3",
                Some(&snap_c2),
                T0 + 35,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        assert_eq!(
            started_third,
            ReviewAttemptTransition::Started {
                attempt_id: "a-3".to_string(),
            }
        );

        let seq_policy = cross_provider_policy(2, false);
        let mut seq_session = ReviewRunSession::new(&NewReviewRunSessionInput {
            run_id: "run-seq-tamper",
            owner_id: "owner-1",
            policy: &seq_policy,
            catalog: &catalog,
            floor: ReviewFloor::CrossProvider,
            min_approvals: 2,
        })
        .unwrap();
        seq_session
            .open_round(&OpenReviewRoundInput {
                round_id: "r-1",
                target_sha: SHA_1,
                target_tree_hash: TREE_1,
                now_ms: T0,
            })
            .unwrap();
        seq_session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-a",
                attempt_id: "sa-1",
                candidate: &seq_policy.slots[0].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_c1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();
        seq_session
            .queue_slot_attempt(&QueueRoundSlotInput {
                slot_id: "slot-b",
                attempt_id: "sb-1",
                candidate: &seq_policy.slots[1].primary,
                catalog: Some(&catalog),
                expected_billing_mode: Some(ReviewCandidateBillingMode::Subscription),
                snapshot: Some(&snap_x1),
                now_ms: T0 + 10,
                max_verification_age_ms: DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            })
            .unwrap();

        let mut zero_cap = seq_session.clone();
        zero_cap.effective_max_parallel = 0;
        let zero_err = zero_cap
            .begin_slot_attempt_execution(
                "slot-a",
                "sa-1",
                Some(&snap_c1),
                T0 + 15,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap_err();
        assert_eq!(
            zero_err.code,
            ReviewRoundErrorCode::ParallelConcurrencyCapReached
        );
        assert_eq!(
            zero_cap.rounds[0].ledger.attempts[0].status,
            ReviewAttemptStatus::Queued
        );

        seq_session.effective_max_parallel = 99;
        seq_session
            .begin_slot_attempt_execution(
                "slot-a",
                "sa-1",
                Some(&snap_c1),
                T0 + 20,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap();
        let clamped_err = seq_session
            .begin_slot_attempt_execution(
                "slot-b",
                "sb-1",
                Some(&snap_x1),
                T0 + 25,
                DEFAULT_ENTITLEMENT_MAX_AGE_MS,
            )
            .unwrap_err();
        assert_eq!(
            clamped_err.code,
            ReviewRoundErrorCode::ParallelConcurrencyCapReached
        );
        assert_eq!(
            seq_session.rounds[0].ledger.attempts[1].status,
            ReviewAttemptStatus::Queued
        );
    }
}
