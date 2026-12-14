use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::breaker::{
    BreakerAck, BreakerCause, BreakerEvent, BreakerGuards, BreakerMetricsSnapshot, BreakerReport,
    BreakerState, BreakerThresholds, check_breaker_invariants, evaluate_breaker,
    evaluate_snapshot_breaches,
};
use crate::eligibility::{HumanSlotEvidence, MergeEligibility, Principal};
use crate::judge::{CoverageTerminal, GateDecision};
use crate::rounds::{
    DEFAULT_REVIEW_ROUNDS, GateEvent, HumanAction, MAX_REJECTIONS_PER_ROUND, RoundFoldError,
    RoundStage, RoundState, apply_round_event, is_review_round_cap_reached,
    is_review_round_exceeded, next_review_round_within, validate_review_max_rounds,
};
use crate::sha256_hex;
use crate::submission::{
    FindingCloser, FindingOutcome, FindingRecord, FindingState, Lens, Severity, Verdict,
};
use crate::tier::RiskTier;

pub const CONFORM_SCHEMA: &str = "af-review-gate-conform/1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EligibilityTraceEvent {
    pub head_sha: String,
    pub tier: RiskTier,
    pub requested_by: Principal,
    #[serde(default)]
    pub human_slot_evidence: Option<HumanSlotEvidence>,
    pub eligibility: MergeEligibility,
    #[serde(default)]
    pub allow_standard_human_requested: bool,
    #[serde(default)]
    pub trusted_requesters: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    tag = "stream",
    content = "payload",
    rename_all = "snake_case"
)]
pub enum TraceEntry {
    Round(GateEvent),
    Breaker(BreakerEvent),
    Eligibility(EligibilityTraceEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConformGuards {
    pub enforce_model_oracle: bool,
    pub reject_empty_trace: bool,
}

impl Default for ConformGuards {
    fn default() -> Self {
        Self {
            enforce_model_oracle: true,
            reject_empty_trace: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConformViolation {
    pub line: usize,
    pub stream: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConformReport {
    pub schema: String,
    pub entries_checked: usize,
    pub parse_errors: usize,
    pub valid: bool,
    pub violations: Vec<ConformViolation>,
    pub final_round_state: Option<RoundState>,
    pub final_breaker_report: Option<BreakerReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_eligibility: Option<MergeEligibility>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OracleStage {
    Start,
    Reviewing,
    Revising,
    Accepted,
    Stale,
    NeedsHuman,
    Merged,
    Closed,
}

struct ModelOracle {
    stage: OracleStage,
    current_head: Option<String>,
    manifest_head: Option<String>,
    accepted_head: Option<String>,
    round: u8,
    opened_rounds: u8,
    max_rounds: u8,
    rejections_in_round: u8,
    coverage: Option<CoverageTerminal>,
    open_blocking_ids: BTreeSet<String>,
    closed_records: BTreeMap<String, FindingRecord>,
    cap_reached_needs_human: bool,
    human_decision_seen: bool,
    breaker_open: bool,
    breaker_ever_tripped: bool,
    breaker_closed_via_authorized_ack: bool,
    breaker_active_breaches: Vec<BreakerCause>,
    breaker_trip_causes: Vec<BreakerCause>,
    breaker_tripping_observations: Vec<(u64, BreakerMetricsSnapshot)>,
    breaker_tripped_generation: Option<u64>,
    breaker_latest_generation: Option<u64>,
    breaker_last_valid_ack_generation: Option<u64>,
    breaker_consumed_record_refs: BTreeSet<String>,
    last_eligibility: Option<MergeEligibility>,
    last_eligibility_head: Option<String>,
}

impl Default for ModelOracle {
    fn default() -> Self {
        Self {
            stage: OracleStage::Start,
            current_head: None,
            manifest_head: None,
            accepted_head: None,
            round: 0,
            opened_rounds: 0,
            max_rounds: DEFAULT_REVIEW_ROUNDS,
            rejections_in_round: 0,
            coverage: None,
            open_blocking_ids: BTreeSet::new(),
            closed_records: BTreeMap::new(),
            cap_reached_needs_human: false,
            human_decision_seen: false,
            breaker_open: false,
            breaker_ever_tripped: false,
            breaker_closed_via_authorized_ack: false,
            breaker_active_breaches: Vec::new(),
            breaker_trip_causes: Vec::new(),
            breaker_tripping_observations: Vec::new(),
            breaker_tripped_generation: None,
            breaker_latest_generation: None,
            breaker_last_valid_ack_generation: None,
            breaker_consumed_record_refs: BTreeSet::new(),
            last_eligibility: None,
            last_eligibility_head: None,
        }
    }
}

impl ModelOracle {
    fn step_round(
        &mut self,
        line_no: usize,
        event: &GateEvent,
        violations: &mut Vec<ConformViolation>,
    ) {
        if matches!(self.stage, OracleStage::Merged | OracleStage::Closed) {
            violations.push(ConformViolation {
                line: line_no,
                stream: "round".to_string(),
                code: "already_terminal".to_string(),
                message: format!(
                    "model oracle: cannot apply event after terminal stage {:?}",
                    self.stage
                ),
            });
            return;
        }

        if self.stage == OracleStage::NeedsHuman {
            let GateEvent::HumanDecision {
                record_ref,
                action,
                target_finding_id,
                ..
            } = event
            else {
                violations.push(ConformViolation {
                    line: line_no,
                    stream: "round".to_string(),
                    code: "i4_needs_human_requires_human_decision".to_string(),
                    message: "I4: only HumanDecision may exit NeedsHuman".to_string(),
                });
                return;
            };
            self.apply_human_decision(
                line_no,
                record_ref,
                *action,
                target_finding_id.as_deref(),
                violations,
            );
            self.check_invariants(line_no, "round", violations);
            return;
        }

        match event {
            GateEvent::ManifestBuilt {
                head_sha, round, ..
            } => {
                if is_review_round_exceeded(*round, self.max_rounds) {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "i1_round_cap_exceeded".to_string(),
                        message: format!(
                            "I1: manifest_built round {round} exceeded MAX_REVIEW_ROUNDS ({})",
                            self.max_rounds
                        ),
                    });
                }

                if self.stage == OracleStage::Reviewing {
                    let is_refresh = self.current_head.as_deref() == Some(head_sha.as_str())
                        && self.manifest_head.as_deref() != Some(head_sha.as_str())
                        && *round == self.round;
                    if !is_refresh {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "round".to_string(),
                            code: "invalid_transition".to_string(),
                            message: "model oracle: unexpected manifest_built in Reviewing"
                                .to_string(),
                        });
                        return;
                    }
                    self.manifest_head = Some(head_sha.clone());
                } else if matches!(
                    self.stage,
                    OracleStage::Start | OracleStage::Revising | OracleStage::Stale
                ) {
                    if let Some(cur) = self.current_head.as_deref()
                        && cur != head_sha.as_str()
                    {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "round".to_string(),
                            code: "invalid_transition".to_string(),
                            message: "model oracle: manifest_built head mismatch".to_string(),
                        });
                        return;
                    }
                    if next_review_round_within(
                        usize::from(self.opened_rounds.max(self.round)),
                        self.max_rounds,
                    )
                    .is_none()
                    {
                        self.stage = OracleStage::NeedsHuman;
                        self.manifest_head = None;
                        self.accepted_head = None;
                        self.rejections_in_round = 0;
                        self.cap_reached_needs_human = true;
                    } else if *round != self.round.saturating_add(1) {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "round".to_string(),
                            code: "invalid_transition".to_string(),
                            message: format!(
                                "model oracle: expected round {}, got {round}",
                                self.round.saturating_add(1)
                            ),
                        });
                        return;
                    } else {
                        self.stage = OracleStage::Reviewing;
                        self.round = *round;
                        self.opened_rounds = self.opened_rounds.saturating_add(1);
                        self.rejections_in_round = 0;
                        self.current_head = Some(head_sha.clone());
                        self.manifest_head = Some(head_sha.clone());
                        self.accepted_head = None;
                        self.last_eligibility = None;
                        self.last_eligibility_head = None;
                    }
                } else {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "invalid_transition".to_string(),
                        message: format!(
                            "model oracle: invalid manifest_built in stage {:?}",
                            self.stage
                        ),
                    });
                    return;
                }
            }
            GateEvent::HeadUpdated { new_head_sha, .. } => {
                self.current_head = Some(new_head_sha.clone());
                if self.stage == OracleStage::Accepted
                    && self.accepted_head.as_deref() != Some(new_head_sha.as_str())
                {
                    self.stage = OracleStage::Stale;
                    self.accepted_head = None;
                }
            }
            GateEvent::SubmissionJudged {
                head_sha,
                verdict,
                decision,
                coverage_terminal,
                findings,
                resolved_finding_ids,
            } => {
                if self.stage != OracleStage::Reviewing {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "invalid_transition".to_string(),
                        message: format!(
                            "model oracle: invalid submission_judged in stage {:?}",
                            self.stage
                        ),
                    });
                    return;
                }
                self.coverage = Some(*coverage_terminal);
                match decision {
                    GateDecision::Reject => {
                        if self.manifest_head.as_deref() != Some(head_sha.as_str())
                            && self.manifest_head == self.current_head
                        {
                            violations.push(ConformViolation {
                                line: line_no,
                                stream: "round".to_string(),
                                code: "i2_invariant_violation".to_string(),
                                message:
                                    "I2: rejected submission head mismatches active manifest head"
                                        .to_string(),
                            });
                            return;
                        }
                        if self.rejections_in_round < MAX_REJECTIONS_PER_ROUND {
                            self.rejections_in_round = self.rejections_in_round.saturating_add(1);
                        } else {
                            self.stage = OracleStage::NeedsHuman;
                            self.rejections_in_round = 0;
                            self.manifest_head = None;
                            self.coverage = Some(CoverageTerminal::Failed);
                            if is_review_round_cap_reached(self.round, self.max_rounds) {
                                self.cap_reached_needs_human = true;
                            }
                        }
                    }
                    GateDecision::NeedsHuman => {
                        self.stage = OracleStage::NeedsHuman;
                        self.rejections_in_round = 0;
                        self.manifest_head = None;
                        if is_review_round_cap_reached(self.round, self.max_rounds) {
                            self.cap_reached_needs_human = true;
                        }
                    }
                    GateDecision::Accept => {
                        if self.manifest_head != self.current_head
                            || self.manifest_head.as_deref() != Some(head_sha.as_str())
                        {
                            violations.push(ConformViolation {
                                line: line_no,
                                stream: "round".to_string(),
                                code: "i2_invariant_violation".to_string(),
                                message: "I2: accepted submission head mismatches manifest or current head".to_string(),
                            });
                            return;
                        }

                        for id in resolved_finding_ids {
                            self.open_blocking_ids.remove(id);
                        }

                        let mut i9_failed = false;
                        for rec in findings {
                            if rec.state == FindingState::Closed {
                                if oracle_violates_i9(rec)
                                    || (oracle_requires_closer_approval(rec)
                                        && !is_authorized_submission_closer(
                                            rec, head_sha, self.round,
                                        ))
                                {
                                    i9_failed = true;
                                    violations.push(ConformViolation {
                                        line: line_no,
                                        stream: "round".to_string(),
                                        code: "i9_invariant_violation".to_string(),
                                        message: format!(
                                            "I9: finding '{}' closed without authorized outcome/closer",
                                            rec.finding_id
                                        ),
                                    });
                                } else {
                                    self.open_blocking_ids.remove(&rec.finding_id);
                                    self.closed_records
                                        .insert(rec.finding_id.clone(), rec.clone());
                                }
                            } else if rec.state == FindingState::Open
                                && oracle_requires_closer_approval(rec)
                            {
                                self.closed_records.remove(&rec.finding_id);
                                self.open_blocking_ids.insert(rec.finding_id.clone());
                            }
                        }
                        if i9_failed {
                            return;
                        }

                        match verdict {
                            Verdict::Approve => {
                                if *coverage_terminal != CoverageTerminal::Complete {
                                    violations.push(ConformViolation {
                                        line: line_no,
                                        stream: "round".to_string(),
                                        code: "i5_invariant_violation".to_string(),
                                        message: "I5: accepted Approve without Complete coverage"
                                            .to_string(),
                                    });
                                    return;
                                }
                                if !self.open_blocking_ids.is_empty() {
                                    violations.push(ConformViolation {
                                        line: line_no,
                                        stream: "round".to_string(),
                                        code: "r9_unresolved_blocking_finding".to_string(),
                                        message:
                                            "R9: accepted Approve with unresolved blocking finding"
                                                .to_string(),
                                    });
                                    return;
                                }
                                self.stage = OracleStage::Accepted;
                                self.accepted_head = Some(head_sha.clone());
                                self.manifest_head = None;
                                self.rejections_in_round = 0;
                            }
                            Verdict::RequestChanges => {
                                self.manifest_head = None;
                                self.rejections_in_round = 0;
                                if is_review_round_cap_reached(self.round, self.max_rounds) {
                                    self.stage = OracleStage::NeedsHuman;
                                    self.cap_reached_needs_human = true;
                                } else {
                                    self.stage = OracleStage::Revising;
                                }
                            }
                        }
                    }
                }
            }
            GateEvent::HumanDecision {
                record_ref,
                action,
                target_finding_id,
                ..
            } => {
                self.apply_human_decision(
                    line_no,
                    record_ref,
                    *action,
                    target_finding_id.as_deref(),
                    violations,
                );
            }
        }

        self.check_invariants(line_no, "round", violations);
    }

    fn apply_human_decision(
        &mut self,
        line_no: usize,
        record_ref: &str,
        action: HumanAction,
        target_finding_id: Option<&str>,
        violations: &mut Vec<ConformViolation>,
    ) {
        match action {
            HumanAction::ApproveAndMerge => {
                if !matches!(self.stage, OracleStage::Accepted | OracleStage::NeedsHuman) {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "invalid_transition".to_string(),
                        message: format!(
                            "model oracle: invalid human approve_and_merge in stage {:?}",
                            self.stage
                        ),
                    });
                    return;
                }
                self.human_decision_seen = true;
                self.stage = OracleStage::Merged;
            }
            HumanAction::Close => {
                self.human_decision_seen = true;
                self.stage = OracleStage::Closed;
            }
            HumanAction::ResolveFinding { .. } => {
                if record_ref.trim().is_empty() {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "invalid_transition".to_string(),
                        message: "model oracle: blank record_ref on human resolve_finding"
                            .to_string(),
                    });
                    return;
                }
                let Some(id) = target_finding_id.map(str::trim).filter(|s| !s.is_empty()) else {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "round".to_string(),
                        code: "invalid_transition".to_string(),
                        message: "model oracle: missing target_finding_id on human resolve_finding"
                            .to_string(),
                    });
                    return;
                };
                self.human_decision_seen = true;
                self.open_blocking_ids.remove(id);
            }
        }
    }

    fn step_breaker(
        &mut self,
        line_no: usize,
        event: &BreakerEvent,
        thresholds: &BreakerThresholds,
        policy_breaker_ack: Option<&str>,
        violations: &mut Vec<ConformViolation>,
    ) {
        let normalized_policy_ack = policy_breaker_ack
            .map(str::trim)
            .filter(|ack| !ack.is_empty());

        match event {
            BreakerEvent::InputObserved {
                generation,
                metrics_snapshot,
            } => {
                let mut breaches = evaluate_snapshot_breaches(metrics_snapshot, thresholds);
                if let Some(prev) = self.breaker_latest_generation
                    && *generation <= prev
                {
                    violations.push(ConformViolation {
                        line: line_no,
                        stream: "breaker".to_string(),
                        code: "breaker_non_monotonic_generation".to_string(),
                        message: format!(
                            "GEN-ORDER: non-monotonic breaker observation generation {generation} <= {prev}"
                        ),
                    });
                    breaches.push(BreakerCause::NonMonotonicGeneration {
                        previous: prev,
                        observed: *generation,
                    });
                }

                for cause in &breaches {
                    if matches!(cause, BreakerCause::InvalidSnapshotCounts { .. }) {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "breaker".to_string(),
                            code: "breaker_invalid_snapshot_counts".to_string(),
                            message: cause.summary(),
                        });
                    }
                }

                breaches.sort();
                breaches.dedup();
                let effective_gen = self
                    .breaker_latest_generation
                    .map_or(*generation, |prev| prev.max(*generation));
                self.breaker_latest_generation = Some(effective_gen);
                self.breaker_active_breaches = breaches.clone();

                if !breaches.is_empty() {
                    self.breaker_open = true;
                    self.breaker_ever_tripped = true;
                    self.breaker_closed_via_authorized_ack = false;
                    self.breaker_tripped_generation = Some(
                        self.breaker_tripped_generation
                            .map_or(effective_gen, |prev| prev.max(effective_gen)),
                    );
                    self.breaker_tripping_observations
                        .push((*generation, metrics_snapshot.clone()));
                    for cause in &breaches {
                        if !self.breaker_trip_causes.contains(cause) {
                            self.breaker_trip_causes.push(cause.clone());
                        }
                    }
                    self.breaker_trip_causes.sort();
                }
            }
            BreakerEvent::HumanAck(ack) => {
                self.verify_breaker_human_ack(
                    line_no,
                    ack,
                    thresholds,
                    normalized_policy_ack,
                    violations,
                );
            }
        }

        self.check_invariants(line_no, "breaker", violations);
    }

    fn verify_breaker_human_ack(
        &mut self,
        line_no: usize,
        ack: &BreakerAck,
        thresholds: &BreakerThresholds,
        normalized_policy_ack: Option<&str>,
        violations: &mut Vec<ConformViolation>,
    ) {
        if !self.breaker_open {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: "I7: breaker human ack rejected (breaker_not_open)".to_string(),
            });
            return;
        }
        if !ack.principal.is_valid_af_human() {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: "I7: breaker human ack rejected (non_human_principal)".to_string(),
            });
            return;
        }
        let norm_ref = ack.record_ref.trim().to_string();
        if norm_ref.is_empty() {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: "I7: breaker human ack rejected (blank_record_ref)".to_string(),
            });
            return;
        }
        if self.breaker_consumed_record_refs.contains(&norm_ref) {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: format!("I7: breaker human ack rejected (replayed_record_ref:{norm_ref})"),
            });
            return;
        }
        let min_required_gen = self.breaker_tripped_generation.unwrap_or(0).max(
            self.breaker_last_valid_ack_generation
                .map_or(0, |prev| prev.saturating_add(1)),
        );
        if ack.ack_generation < min_required_gen {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: format!(
                    "I7: breaker human ack rejected (stale_ack_generation:{}<{min_required_gen})",
                    ack.ack_generation
                ),
            });
            return;
        }
        if let Some(latest) = self.breaker_latest_generation
            && ack.ack_generation > latest
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: format!(
                    "I7: breaker human ack rejected (future_ack_generation:{}>{latest})",
                    ack.ack_generation
                ),
            });
            return;
        }
        if !self.breaker_active_breaches.is_empty() {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: "I7: breaker human ack rejected (guardrail_still_breached)".to_string(),
            });
            return;
        }

        let current_trip_id = self.compute_current_trip_id(thresholds);
        if normalized_policy_ack != Some(current_trip_id.as_str()) {
            violations.push(ConformViolation {
                line: line_no,
                stream: "breaker".to_string(),
                code: "i7_rejected_ack".to_string(),
                message: format!(
                    "I7: breaker human ack rejected (missing_or_mismatched_policy_ack:{current_trip_id})"
                ),
            });
            return;
        }

        self.breaker_consumed_record_refs.insert(norm_ref);
        self.breaker_last_valid_ack_generation =
            self.breaker_latest_generation.or(Some(ack.ack_generation));
        self.breaker_open = false;
        self.breaker_closed_via_authorized_ack = true;
    }

    fn compute_current_trip_id(&self, thresholds: &BreakerThresholds) -> String {
        let obs_payload = serde_json::to_vec(&(&self.breaker_tripping_observations, thresholds))
            .unwrap_or_default();
        let obs_hash = sha256_hex(&obs_payload);
        let trip_payload = serde_json::to_vec(&(
            self.breaker_tripped_generation,
            &self.breaker_trip_causes,
            obs_hash,
        ))
        .unwrap_or_default();
        let digest = sha256_hex(&trip_payload);
        let prefix = digest.get(..16).unwrap_or(&digest);
        format!("trip-{prefix}")
    }

    fn step_eligibility(
        &mut self,
        line_no: usize,
        event: &EligibilityTraceEvent,
        violations: &mut Vec<ConformViolation>,
    ) {
        self.last_eligibility = Some(event.eligibility);
        self.last_eligibility_head = Some(event.head_sha.clone());

        if event.eligibility != MergeEligibility::Auto {
            return;
        }

        if event.tier == RiskTier::HumanRequired {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i6_invariant_violation".to_string(),
                message: "I6: Auto eligibility granted for HumanRequired tier".to_string(),
            });
        }
        if event.tier == RiskTier::Standard
            && (!event.allow_standard_human_requested || !event.requested_by.is_valid_af_human())
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i6_invariant_violation".to_string(),
                message:
                    "I6: Auto eligibility granted for Standard without authorized human requester"
                        .to_string(),
            });
        }
        if event.tier == RiskTier::Low
            && !event
                .requested_by
                .is_trusted_requester(&event.trusted_requesters)
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i6_invariant_violation".to_string(),
                message: "I6: Auto eligibility granted for Low with untrusted requester"
                    .to_string(),
            });
        }
        if let Some(evidence) = event.human_slot_evidence.as_ref()
            && !evidence.is_valid_for_head(&event.head_sha)
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i6_invariant_violation".to_string(),
                message: "I6: Auto eligibility granted with non-human or stale human slot evidence"
                    .to_string(),
            });
        }

        if self.breaker_open {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i7_invariant_violation".to_string(),
                message: "I7: Auto eligibility granted while circuit breaker is open".to_string(),
            });
        }

        if self.current_head.as_deref() != Some(event.head_sha.as_str())
            || self.stage != OracleStage::Accepted
            || self.accepted_head.as_deref() != Some(event.head_sha.as_str())
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i8_invariant_violation".to_string(),
                message: "I8: Auto eligibility granted for stale or unaccepted head".to_string(),
            });
        }

        if self.coverage != Some(CoverageTerminal::Complete) {
            violations.push(ConformViolation {
                line: line_no,
                stream: "eligibility".to_string(),
                code: "i5_invariant_violation".to_string(),
                message: "I5: Auto eligibility granted without Complete coverage".to_string(),
            });
        }

        self.check_invariants(line_no, "eligibility", violations);
    }

    fn check_invariants(
        &self,
        line_no: usize,
        stream: &str,
        violations: &mut Vec<ConformViolation>,
    ) {
        if validate_review_max_rounds(self.max_rounds).is_err()
            || is_review_round_exceeded(self.opened_rounds, self.max_rounds)
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i1_invariant_violation".to_string(),
                message: "I1: opened review rounds exceeded MAX_REVIEW_ROUNDS".to_string(),
            });
        }
        if self.stage == OracleStage::Accepted && self.accepted_head != self.current_head {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i2_invariant_violation".to_string(),
                message: "I2: accepted head does not match current head".to_string(),
            });
        }
        if self.round > self.opened_rounds || self.rejections_in_round > MAX_REJECTIONS_PER_ROUND {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i3_invariant_violation".to_string(),
                message: "I3: rejection counter or round counter violated".to_string(),
            });
        }
        if (is_review_round_cap_reached(self.round, self.max_rounds)
            && self.stage == OracleStage::Revising
            && !self.human_decision_seen)
            || (self.cap_reached_needs_human
                && self.stage != OracleStage::NeedsHuman
                && !self.human_decision_seen)
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i4_invariant_violation".to_string(),
                message: "I4: post-cap review exited NeedsHuman without human decision".to_string(),
            });
        }
        if self.stage == OracleStage::Accepted && self.coverage != Some(CoverageTerminal::Complete)
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i5_invariant_violation".to_string(),
                message: "I5: Accepted state reached without Complete coverage".to_string(),
            });
        }
        if self.breaker_ever_tripped
            && !self.breaker_open
            && !self.breaker_closed_via_authorized_ack
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i7_invariant_violation".to_string(),
                message: "I7: breaker closed without valid human ack and policy ack".to_string(),
            });
        }
        if self.last_eligibility == Some(MergeEligibility::Auto)
            && self.last_eligibility_head != self.current_head
            && self.stage == OracleStage::Accepted
        {
            violations.push(ConformViolation {
                line: line_no,
                stream: stream.to_string(),
                code: "i8_invariant_violation".to_string(),
                message: "I8: Auto eligibility outlived current head".to_string(),
            });
        }
    }
}

pub fn check_trace_conformance(
    jsonl: &str,
    thresholds: Option<&BreakerThresholds>,
    policy_breaker_ack: Option<&str>,
) -> ConformReport {
    check_trace_conformance_with_guards(
        jsonl,
        thresholds,
        policy_breaker_ack,
        &ConformGuards::default(),
    )
}

pub fn check_trace_conformance_with_guards(
    jsonl: &str,
    thresholds: Option<&BreakerThresholds>,
    policy_breaker_ack: Option<&str>,
    guards: &ConformGuards,
) -> ConformReport {
    check_trace_conformance_with_policy_rounds(
        jsonl,
        thresholds,
        policy_breaker_ack,
        guards,
        DEFAULT_REVIEW_ROUNDS,
    )
}

pub fn check_trace_conformance_with_policy_rounds(
    jsonl: &str,
    thresholds: Option<&BreakerThresholds>,
    policy_breaker_ack: Option<&str>,
    guards: &ConformGuards,
    max_rounds: u8,
) -> ConformReport {
    let effective_thresholds = thresholds.cloned().unwrap_or_default();
    let mut violations = Vec::new();
    if let Err(err) = effective_thresholds.validate() {
        violations.push(ConformViolation {
            line: 0,
            stream: "breaker".to_string(),
            code: "invalid_thresholds".to_string(),
            message: err,
        });
    }
    if let Err(err) = validate_review_max_rounds(max_rounds) {
        violations.push(ConformViolation {
            line: 0,
            stream: "round".to_string(),
            code: err.code.as_str().to_string(),
            message: err.message,
        });
    }

    let mut entries_checked = 0usize;
    let mut parse_errors = 0usize;
    let mut saw_round = false;
    let mut saw_breaker = false;
    let mut final_eligibility: Option<MergeEligibility> = None;
    let mut round_state = RoundState {
        max_rounds,
        ..RoundState::default()
    };
    let mut breaker_events: Vec<BreakerEvent> = Vec::new();
    let mut breaker_report: Option<BreakerReport> = None;
    let mut oracle = ModelOracle {
        max_rounds,
        ..ModelOracle::default()
    };

    for (idx, raw_line) in jsonl.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let entry = match serde_json::from_str::<TraceEntry>(trimmed) {
            Ok(parsed) => parsed,
            Err(err) => {
                parse_errors = parse_errors.saturating_add(1);
                violations.push(ConformViolation {
                    line: line_no,
                    stream: "parse".to_string(),
                    code: "parse_error".to_string(),
                    message: format!("invalid trace JSONL entry: {err}"),
                });
                continue;
            }
        };

        entries_checked = entries_checked.saturating_add(1);

        match entry {
            TraceEntry::Round(event) => {
                saw_round = true;
                let before_oracle_viols = violations.len();
                if guards.enforce_model_oracle {
                    oracle.step_round(line_no, &event, &mut violations);
                }
                let oracle_rejected = violations.len() > before_oracle_viols;

                match apply_round_event(&round_state, &event) {
                    Ok(next_state) => {
                        round_state = next_state;
                        for inv in round_state.check_invariants() {
                            if !oracle_rejected {
                                violations.push(ConformViolation {
                                    line: line_no,
                                    stream: "round".to_string(),
                                    code: round_invariant_code(inv).to_string(),
                                    message: inv.to_string(),
                                });
                            }
                        }
                        if guards.enforce_model_oracle
                            && !oracle_rejected
                            && !stages_match(oracle.stage, round_state.stage)
                        {
                            violations.push(ConformViolation {
                                line: line_no,
                                stream: "round".to_string(),
                                code: "model_impl_divergence".to_string(),
                                message: format!(
                                    "model oracle stage {:?} diverged from fold stage {:?}",
                                    oracle.stage, round_state.stage
                                ),
                            });
                        }
                    }
                    Err(err) => {
                        if !oracle_rejected {
                            violations.push(ConformViolation {
                                line: line_no,
                                stream: "round".to_string(),
                                code: round_fold_error_code(&err).to_string(),
                                message: err.to_string(),
                            });
                        }
                    }
                }
            }
            TraceEntry::Breaker(event) => {
                saw_breaker = true;
                let is_human_ack = matches!(event, BreakerEvent::HumanAck(_));
                let before_oracle_viols = violations.len();
                if guards.enforce_model_oracle {
                    oracle.step_breaker(
                        line_no,
                        &event,
                        &effective_thresholds,
                        policy_breaker_ack,
                        &mut violations,
                    );
                }
                let oracle_rejected = violations.len() > before_oracle_viols;
                breaker_events.push(event);

                let report = evaluate_breaker(
                    &breaker_events,
                    &effective_thresholds,
                    policy_breaker_ack,
                    &BreakerGuards::default(),
                );

                for inv in check_breaker_invariants(
                    &breaker_events,
                    &effective_thresholds,
                    policy_breaker_ack,
                    &report,
                    None,
                ) {
                    if !oracle_rejected {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "breaker".to_string(),
                            code: "i7_breaker_invariant".to_string(),
                            message: inv.to_string(),
                        });
                    }
                }

                let prefix_unacked = evaluate_breaker(
                    &breaker_events,
                    &effective_thresholds,
                    None,
                    &BreakerGuards::default(),
                );
                let expected_open = if report.acked_by.is_some() || is_human_ack {
                    report.state == BreakerState::Open
                } else {
                    prefix_unacked.state == BreakerState::Open
                };

                if guards.enforce_model_oracle && !oracle_rejected {
                    if oracle.breaker_open != expected_open {
                        violations.push(ConformViolation {
                            line: line_no,
                            stream: "breaker".to_string(),
                            code: "model_impl_divergence".to_string(),
                            message: format!(
                                "model oracle breaker_open={} diverged from breaker report state {:?}",
                                oracle.breaker_open, report.state
                            ),
                        });
                    } else if oracle.breaker_open && report.state == BreakerState::Open {
                        let oracle_trip_id = oracle.compute_current_trip_id(&effective_thresholds);
                        if report.trip_id.as_deref() != Some(oracle_trip_id.as_str()) {
                            violations.push(ConformViolation {
                                line: line_no,
                                stream: "breaker".to_string(),
                                code: "model_impl_divergence".to_string(),
                                message: format!(
                                    "model oracle trip_id '{}' diverged from breaker report trip_id {:?}",
                                    oracle_trip_id, report.trip_id
                                ),
                            });
                        }
                    }
                }

                breaker_report = Some(report);
            }
            TraceEntry::Eligibility(event) => {
                final_eligibility = Some(event.eligibility);
                if guards.enforce_model_oracle {
                    oracle.step_eligibility(line_no, &event, &mut violations);
                }
            }
        }
    }

    if entries_checked == 0 && parse_errors == 0 && guards.reject_empty_trace {
        violations.push(ConformViolation {
            line: 0,
            stream: "trace".to_string(),
            code: "empty_trace".to_string(),
            message: "trace contains zero events (fail-closed)".to_string(),
        });
    }

    let valid = parse_errors == 0 && violations.is_empty();
    ConformReport {
        schema: CONFORM_SCHEMA.to_string(),
        entries_checked,
        parse_errors,
        valid,
        violations,
        final_round_state: saw_round.then_some(round_state),
        final_breaker_report: if saw_breaker { breaker_report } else { None },
        final_eligibility,
    }
}

fn oracle_requires_closer_approval(rec: &FindingRecord) -> bool {
    matches!(rec.severity, Severity::Blocking | Severity::Major) || rec.lens == Lens::Security
}

fn oracle_violates_i9(rec: &FindingRecord) -> bool {
    if rec.state != FindingState::Closed || !oracle_requires_closer_approval(rec) {
        return false;
    }
    match (rec.outcome, rec.closed_by.as_ref()) {
        (Some(FindingOutcome::Fixed), Some(FindingCloser::Diff { head })) => head.trim().is_empty(),
        (Some(FindingOutcome::Fixed), Some(FindingCloser::Human { record_ref })) => {
            record_ref.trim().is_empty()
        }
        (
            Some(
                FindingOutcome::ReviewerWrong
                | FindingOutcome::Intentional
                | FindingOutcome::NotWorthFixing,
            ),
            Some(FindingCloser::ReviewerAccepted { round }),
        ) => *round == 0,
        (
            Some(
                FindingOutcome::ReviewerWrong
                | FindingOutcome::Intentional
                | FindingOutcome::NotWorthFixing,
            ),
            Some(FindingCloser::Human { record_ref }),
        ) => record_ref.trim().is_empty(),
        _ => true,
    }
}

fn is_authorized_submission_closer(rec: &FindingRecord, head_sha: &str, current_round: u8) -> bool {
    match (rec.outcome, rec.closed_by.as_ref()) {
        (Some(FindingOutcome::Fixed), Some(FindingCloser::Diff { head })) => {
            !head.trim().is_empty() && head == head_sha
        }
        (
            Some(
                FindingOutcome::ReviewerWrong
                | FindingOutcome::Intentional
                | FindingOutcome::NotWorthFixing,
            ),
            Some(FindingCloser::ReviewerAccepted { round }),
        ) => *round >= 1 && *round == current_round,
        _ => false,
    }
}

fn stages_match(oracle: OracleStage, fold: RoundStage) -> bool {
    matches!(
        (oracle, fold),
        (OracleStage::Start, RoundStage::Start)
            | (OracleStage::Reviewing, RoundStage::Reviewing)
            | (OracleStage::Revising, RoundStage::Revising)
            | (OracleStage::Accepted, RoundStage::Accepted)
            | (OracleStage::Stale, RoundStage::Stale)
            | (OracleStage::NeedsHuman, RoundStage::NeedsHuman)
            | (OracleStage::Merged, RoundStage::Merged)
            | (OracleStage::Closed, RoundStage::Closed)
    )
}

fn round_fold_error_code(err: &RoundFoldError) -> &'static str {
    match err {
        RoundFoldError::AlreadyTerminal(_) => "already_terminal",
        RoundFoldError::NeedsHumanRequiresHumanDecision => "i4_needs_human_requires_human_decision",
        RoundFoldError::InvalidTransition { .. } => "invalid_transition",
        RoundFoldError::InvariantViolation(msg) => round_invariant_code(msg),
    }
}

fn round_invariant_code(msg: &str) -> &'static str {
    if msg.starts_with("I1:") {
        "i1_invariant_violation"
    } else if msg.starts_with("I2:") {
        "i2_invariant_violation"
    } else if msg.starts_with("I3:") {
        "i3_invariant_violation"
    } else if msg.starts_with("I4:") {
        "i4_invariant_violation"
    } else if msg.starts_with("I5:") {
        "i5_invariant_violation"
    } else if msg.starts_with("I9:") {
        "i9_invariant_violation"
    } else if msg.starts_with("R9:") {
        "r9_unresolved_blocking_finding"
    } else {
        "round_invariant_violation"
    }
}
