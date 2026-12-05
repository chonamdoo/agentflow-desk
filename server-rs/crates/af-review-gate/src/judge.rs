use std::collections::{BTreeMap, BTreeSet};

use af_arch_lint::glob::normalize_posix_path;
use serde::{Deserialize, Serialize};

use crate::manifest::{DiffIntegrity, ItemDisposition, ReviewManifest};
use crate::position::{PositionOutcome, verify_finding_position};
use crate::rounds::{MAX_REJECTIONS_PER_ROUND, MAX_REVIEW_ROUNDS, RoundState};
use crate::submission::{
    ClaimState, FindingCloser, FindingOutcome, FindingRecord, FindingResponse, FindingState,
    ReviewSubmission, Verdict, compute_finding_id,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateGuards {
    pub check_head_match: bool,
    pub check_diff_integrity: bool,
    pub check_coverage_complete: bool,
    pub check_unknown_paths: bool,
    pub check_skipped_coverage: bool,
    pub check_finding_grounding: bool,
    pub check_approve_without_blocking: bool,
    pub check_rereview_scope: bool,
    pub check_unresolved_findings: bool,
    pub check_policy_paths: bool,
    pub check_round_cap: bool,
}

impl Default for GateGuards {
    fn default() -> Self {
        Self {
            check_head_match: true,
            check_diff_integrity: true,
            check_coverage_complete: true,
            check_unknown_paths: true,
            check_skipped_coverage: true,
            check_finding_grounding: true,
            check_approve_without_blocking: true,
            check_rereview_scope: true,
            check_unresolved_findings: true,
            check_policy_paths: true,
            check_round_cap: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateDecision {
    Accept,
    Reject,
    NeedsHuman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageTerminal {
    Complete,
    Partial,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageOutcome {
    pub total: usize,
    pub reviewed: usize,
    pub skipped: usize,
    pub unmentioned: usize,
    pub excluded: usize,
    pub unmentioned_paths: Vec<String>,
    pub terminal: CoverageTerminal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum GateReason {
    HeadMismatch {
        manifest_head: String,
        submission_head: String,
    },
    DiffIncomplete {
        integrity: DiffIntegrity,
    },
    CoverageIncomplete {
        paths: Vec<String>,
    },
    UnknownPath {
        paths: Vec<String>,
    },
    SkippedWithoutReason {
        paths: Vec<String>,
    },
    PartialCoverageApprove {
        paths: Vec<String>,
    },
    UngroundedFinding {
        indices: Vec<usize>,
    },
    ApproveWithBlocking {
        count: usize,
    },
    UnresolvedFinding {
        finding_ids: Vec<String>,
    },
    PolicyPathTouched {
        paths: Vec<String>,
    },
    SecretPathTouched {
        paths: Vec<String>,
    },
    RoundCapExceeded {
        round: u8,
        max_rounds: u8,
    },
    RejectionCapExceeded {
        rejections: u8,
        max_rejections: u8,
    },
}

impl GateReason {
    fn forces_needs_human(&self) -> bool {
        matches!(
            self,
            Self::RoundCapExceeded { .. }
                | Self::DiffIncomplete { .. }
                | Self::SecretPathTouched { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReport {
    pub manifest_sha256: String,
    pub submission_sha256: String,
    pub effective_verdict: Verdict,
    pub coverage: CoverageOutcome,
    pub positions: Vec<PositionOutcome>,
    #[serde(default)]
    pub out_of_range_findings: Vec<usize>,
    #[serde(default)]
    pub ungrounded_blocking_findings: Vec<usize>,
    pub findings: Vec<FindingRecord>,
    pub decision: GateDecision,
    pub reasons: Vec<GateReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NormalizedClaim {
    Reviewed,
    SkippedWithReason,
    SkippedWithoutReason,
}

pub fn judge(
    manifest: &ReviewManifest,
    submission: &ReviewSubmission,
    round_state: &RoundState,
    guards: &GateGuards,
) -> GateReport {
    let manifest_paths: BTreeSet<String> = manifest.items.iter().map(|i| i.path.clone()).collect();
    let manifest_finding_paths: BTreeSet<String> = manifest
        .items
        .iter()
        .flat_map(|i| std::iter::once(i.path.clone()).chain(i.old_path.clone()))
        .collect();
    let reviewable_paths: Vec<String> = manifest
        .items
        .iter()
        .filter(|i| matches!(i.disposition, ItemDisposition::Reviewable))
        .map(|i| i.path.clone())
        .collect();
    let excluded_count = manifest.items.len().saturating_sub(reviewable_paths.len());

    let mut claim_map: BTreeMap<String, NormalizedClaim> = BTreeMap::new();
    let mut unknown_paths_set: BTreeSet<String> = BTreeSet::new();

    for claim in &submission.coverage {
        let norm = normalize_posix_path(&claim.path);
        if norm.is_empty() || !manifest_paths.contains(&norm) {
            unknown_paths_set.insert(if norm.is_empty() {
                claim.path.clone()
            } else {
                norm
            });
            continue;
        }
        let state = match &claim.state {
            ClaimState::Reviewed => NormalizedClaim::Reviewed,
            ClaimState::Skipped { reason } if reason.trim().is_empty() => {
                NormalizedClaim::SkippedWithoutReason
            }
            ClaimState::Skipped { .. } => NormalizedClaim::SkippedWithReason,
        };
        claim_map
            .entry(norm)
            .and_modify(|existing| {
                *existing = strictest_claim(*existing, state);
            })
            .or_insert(state);
    }

    let mut reviewed = 0usize;
    let mut skipped = 0usize;
    let mut unmentioned_paths = Vec::new();
    let mut skipped_without_reason_paths = Vec::new();
    let mut skipped_with_reason_paths = Vec::new();

    for path in &reviewable_paths {
        match claim_map.get(path) {
            Some(NormalizedClaim::Reviewed) => reviewed += 1,
            Some(NormalizedClaim::SkippedWithReason) => {
                skipped += 1;
                skipped_with_reason_paths.push(path.clone());
            }
            Some(NormalizedClaim::SkippedWithoutReason) => {
                skipped += 1;
                skipped_without_reason_paths.push(path.clone());
            }
            None => unmentioned_paths.push(path.clone()),
        }
    }

    let mut positions = Vec::with_capacity(submission.findings.len());
    let mut out_of_range_findings = Vec::new();
    let mut ungrounded_blocking_indices = Vec::new();
    let mut in_range_blocking_count = 0usize;
    let mut current_finding_ids = BTreeSet::new();
    let mut current_records = Vec::new();

    let is_rereview = manifest.round >= 2 && manifest.range_base_sha != manifest.base_sha;

    for (idx, finding) in submission.findings.iter().enumerate() {
        let outcome = verify_finding_position(manifest, finding);
        let finding_path = finding
            .path
            .as_deref()
            .map(normalize_posix_path)
            .filter(|p| !p.is_empty());

        let is_out_of_range = if guards.check_rereview_scope && is_rereview {
            is_finding_out_of_rereview_range(
                manifest_finding_paths.contains(finding_path.as_deref().unwrap_or("")),
                finding_path.as_deref(),
                finding.line,
                &outcome,
                round_state,
            )
        } else {
            false
        };

        if let Some(ref p) = finding_path
            && !manifest_finding_paths.contains(p)
            && !is_out_of_range
        {
            unknown_paths_set.insert(p.clone());
        }

        if is_out_of_range {
            out_of_range_findings.push(idx);
        } else if finding.blocks_unresolved_approval() {
            in_range_blocking_count += 1;
            if !outcome.is_grounded() {
                ungrounded_blocking_indices.push(idx);
            }
        }

        let finding_id = compute_finding_id(finding);
        current_finding_ids.insert(finding_id.clone());
        if !is_out_of_range {
            current_records.push(FindingRecord {
                finding_id,
                path: finding_path,
                severity: finding.severity,
                lens: finding.lens,
                first_round: manifest.round,
                state: FindingState::Open,
                outcome: None,
                closed_by: None,
                reason_sha256: None,
                repeats: 0,
            });
        }

        positions.push(outcome);
    }

    let (evaluated_prior_records, unresolved_ids) = evaluate_prior_open_findings(
        manifest,
        &submission.responses,
        &current_finding_ids,
        round_state,
    );

    let mut all_findings = evaluated_prior_records;
    for rec in current_records {
        if !all_findings.iter().any(|f| f.finding_id == rec.finding_id) {
            all_findings.push(rec);
        }
    }

    let mut triggered: Vec<(GateDecision, GateReason)> = Vec::new();
    let mut effective_verdict = submission.verdict;
    let mut ungrounded_blocking_findings = Vec::new();
    let mut rejection_cap_hit = false;

    if guards.check_head_match && submission.head_sha != manifest.head_sha {
        triggered.push((
            GateDecision::Reject,
            GateReason::HeadMismatch {
                manifest_head: manifest.head_sha.clone(),
                submission_head: submission.head_sha.clone(),
            },
        ));
    }

    if guards.check_diff_integrity && manifest.integrity != DiffIntegrity::Complete {
        triggered.push((
            GateDecision::NeedsHuman,
            GateReason::DiffIncomplete {
                integrity: manifest.integrity,
            },
        ));
    }

    if guards.check_coverage_complete && !unmentioned_paths.is_empty() {
        triggered.push((
            GateDecision::Reject,
            GateReason::CoverageIncomplete {
                paths: unmentioned_paths.clone(),
            },
        ));
    }

    if guards.check_unknown_paths && !unknown_paths_set.is_empty() {
        triggered.push((
            GateDecision::Reject,
            GateReason::UnknownPath {
                paths: unknown_paths_set.into_iter().collect(),
            },
        ));
    }

    if guards.check_skipped_coverage {
        if !skipped_without_reason_paths.is_empty() {
            triggered.push((
                GateDecision::Reject,
                GateReason::SkippedWithoutReason {
                    paths: skipped_without_reason_paths.clone(),
                },
            ));
        } else if !skipped_with_reason_paths.is_empty() && submission.verdict == Verdict::Approve {
            triggered.push((
                GateDecision::NeedsHuman,
                GateReason::PartialCoverageApprove {
                    paths: skipped_with_reason_paths.clone(),
                },
            ));
        }
    }

    if guards.check_finding_grounding && !ungrounded_blocking_indices.is_empty() {
        if round_state.rejections_in_round >= MAX_REJECTIONS_PER_ROUND {
            ungrounded_blocking_findings = ungrounded_blocking_indices.clone();
            effective_verdict = Verdict::RequestChanges;
            rejection_cap_hit = true;
            triggered.push((
                GateDecision::NeedsHuman,
                GateReason::UngroundedFinding {
                    indices: ungrounded_blocking_indices,
                },
            ));
        } else {
            triggered.push((
                GateDecision::Reject,
                GateReason::UngroundedFinding {
                    indices: ungrounded_blocking_indices,
                },
            ));
        }
    }

    if guards.check_approve_without_blocking
        && submission.verdict == Verdict::Approve
        && in_range_blocking_count > 0
    {
        triggered.push((
            GateDecision::Reject,
            GateReason::ApproveWithBlocking {
                count: in_range_blocking_count,
            },
        ));
    }

    if guards.check_unresolved_findings
        && submission.verdict == Verdict::Approve
        && !unresolved_ids.is_empty()
    {
        triggered.push((
            GateDecision::Reject,
            GateReason::UnresolvedFinding {
                finding_ids: unresolved_ids,
            },
        ));
    }

    if guards.check_policy_paths {
        if !manifest.policy_paths_touched.is_empty() {
            triggered.push((
                GateDecision::NeedsHuman,
                GateReason::PolicyPathTouched {
                    paths: manifest.policy_paths_touched.clone(),
                },
            ));
        }
        let secret_paths: Vec<String> = manifest
            .secret_excluded_paths()
            .into_iter()
            .map(ToString::to_string)
            .collect();
        if !secret_paths.is_empty() {
            triggered.push((
                GateDecision::NeedsHuman,
                GateReason::SecretPathTouched {
                    paths: secret_paths,
                },
            ));
        }
    }

    if guards.check_round_cap {
        let effective_round = manifest
            .round
            .max(submission.round)
            .max(round_state.opened_rounds);
        if effective_round > MAX_REVIEW_ROUNDS {
            triggered.push((
                GateDecision::NeedsHuman,
                GateReason::RoundCapExceeded {
                    round: effective_round,
                    max_rounds: MAX_REVIEW_ROUNDS,
                },
            ));
        }
    }

    let has_hard_needs_human = triggered.iter().any(|(_, r)| r.forces_needs_human());
    let mut decision = if has_hard_needs_human {
        GateDecision::NeedsHuman
    } else {
        triggered
            .first()
            .map(|(d, _)| *d)
            .unwrap_or(GateDecision::Accept)
    };
    let mut reasons: Vec<GateReason> = triggered.into_iter().map(|(_, r)| r).collect();

    if decision == GateDecision::Reject
        && round_state.rejections_in_round >= MAX_REJECTIONS_PER_ROUND
    {
        rejection_cap_hit = true;
        decision = GateDecision::NeedsHuman;
    }

    if rejection_cap_hit {
        reasons.push(GateReason::RejectionCapExceeded {
            rejections: round_state.rejections_in_round.saturating_add(1),
            max_rejections: MAX_REJECTIONS_PER_ROUND,
        });
    }

    let terminal = compute_coverage_terminal(
        guards,
        manifest.integrity,
        unmentioned_paths.len(),
        skipped_without_reason_paths.len(),
        skipped_with_reason_paths.len(),
        rejection_cap_hit,
    );

    let coverage = CoverageOutcome {
        total: reviewable_paths.len(),
        reviewed,
        skipped,
        unmentioned: unmentioned_paths.len(),
        excluded: excluded_count,
        unmentioned_paths,
        terminal,
    };

    GateReport {
        manifest_sha256: manifest.canonical_sha256(),
        submission_sha256: submission.canonical_sha256(),
        effective_verdict,
        coverage,
        positions,
        out_of_range_findings,
        ungrounded_blocking_findings,
        findings: all_findings,
        decision,
        reasons,
    }
}

fn strictest_claim(a: NormalizedClaim, b: NormalizedClaim) -> NormalizedClaim {
    match (a, b) {
        (NormalizedClaim::SkippedWithoutReason, _) | (_, NormalizedClaim::SkippedWithoutReason) => {
            NormalizedClaim::SkippedWithoutReason
        }
        (NormalizedClaim::SkippedWithReason, _) | (_, NormalizedClaim::SkippedWithReason) => {
            NormalizedClaim::SkippedWithReason
        }
        (NormalizedClaim::Reviewed, NormalizedClaim::Reviewed) => NormalizedClaim::Reviewed,
    }
}

fn is_finding_out_of_rereview_range(
    in_current_manifest: bool,
    finding_path: Option<&str>,
    finding_line: Option<u32>,
    outcome: &PositionOutcome,
    round_state: &RoundState,
) -> bool {
    let Some(path) = finding_path else {
        return false;
    };
    if !in_current_manifest {
        return round_state.known_pr_paths.contains(path);
    }
    if matches!(
        outcome,
        PositionOutcome::Ungrounded { reason } if reason == "line_outside_hunk"
    ) && let Some(line) = finding_line
    {
        return round_state.is_line_in_prior_hunks(path, line);
    }
    false
}

fn evaluate_prior_open_findings(
    manifest: &ReviewManifest,
    responses: &[FindingResponse],
    current_finding_ids: &BTreeSet<String>,
    round_state: &RoundState,
) -> (Vec<FindingRecord>, Vec<String>) {
    let is_incremental_diff = manifest.range_base_sha != manifest.base_sha
        && round_state
            .reviewed_heads
            .iter()
            .any(|h| h == &manifest.range_base_sha);
    let is_new_head = !round_state
        .reviewed_heads
        .iter()
        .any(|h| h == &manifest.head_sha);

    let mut touched_in_manifest: BTreeSet<String> = BTreeSet::new();
    for item in &manifest.items {
        touched_in_manifest.insert(normalize_posix_path(&item.path));
        if let Some(old) = item.old_path.as_deref() {
            touched_in_manifest.insert(normalize_posix_path(old));
        }
    }

    let response_map: BTreeMap<&str, &FindingResponse> = responses
        .iter()
        .map(|r| (r.finding_id.as_str(), r))
        .collect();

    let mut evaluated = Vec::with_capacity(round_state.open_findings.len());
    let mut unresolved_ids = Vec::new();

    for prior in &round_state.open_findings {
        let mut rec = prior.clone();
        if rec.state == FindingState::Open {
            let re_raised = current_finding_ids.contains(&rec.finding_id);
            let file_touched = rec
                .path
                .as_deref()
                .map(normalize_posix_path)
                .is_some_and(|p| !p.is_empty() && touched_in_manifest.contains(&p));

            if is_incremental_diff && is_new_head && file_touched && !re_raised {
                rec.state = FindingState::Closed;
                rec.outcome = Some(FindingOutcome::Fixed);
                rec.closed_by = Some(FindingCloser::Diff {
                    head: manifest.head_sha.clone(),
                });
            } else if !re_raised
                && let Some(resp) = response_map.get(rec.finding_id.as_str())
                && resp.accepted
                && resp.outcome != Some(FindingOutcome::Fixed)
            {
                rec.state = FindingState::Closed;
                rec.outcome = resp.outcome.or(Some(FindingOutcome::Intentional));
                rec.closed_by = Some(FindingCloser::ReviewerAccepted {
                    round: manifest.round,
                });
                rec.reason_sha256 = resp.reason_sha256.clone();
            }
        }

        if rec.blocks_approval_when_open() {
            unresolved_ids.push(rec.finding_id.clone());
        }
        evaluated.push(rec);
    }

    (evaluated, unresolved_ids)
}

fn compute_coverage_terminal(
    guards: &GateGuards,
    integrity: DiffIntegrity,
    unmentioned_count: usize,
    skipped_without_reason_count: usize,
    skipped_with_reason_count: usize,
    rejection_cap_hit: bool,
) -> CoverageTerminal {
    if rejection_cap_hit {
        return CoverageTerminal::Failed;
    }
    if guards.check_diff_integrity && integrity != DiffIntegrity::Complete {
        return CoverageTerminal::Failed;
    }
    if guards.check_coverage_complete && unmentioned_count > 0 {
        return CoverageTerminal::Failed;
    }
    if guards.check_skipped_coverage && skipped_without_reason_count > 0 {
        return CoverageTerminal::Failed;
    }
    if guards.check_skipped_coverage && skipped_with_reason_count > 0 {
        return CoverageTerminal::Partial;
    }
    CoverageTerminal::Complete
}
