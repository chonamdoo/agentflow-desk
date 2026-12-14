use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use af_arch_lint::glob::normalize_posix_path;
use serde::{Deserialize, Serialize};

use crate::disposition::{requires_closer_approval, violates_i9};
use crate::judge::{CoverageTerminal, GateDecision};
use crate::manifest::HunkRange;
use crate::submission::{
    FindingCloser, FindingOutcome, FindingRecord, FindingState, Lens, Severity, Verdict,
};

pub use af_protocol::review_policy::{
    DEFAULT_REVIEW_ROUNDS, MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS, ReviewPolicyError,
    default_review_max_rounds, is_review_round_cap_reached, is_review_round_exceeded,
    next_review_round, next_review_round_within, validate_review_max_rounds,
};
pub const MAX_REJECTIONS_PER_ROUND: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundStage {
    Start,
    Reviewing,
    Revising,
    Accepted,
    Stale,
    NeedsHuman,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundTerminal {
    Accepted,
    NeedsHuman,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HumanAction {
    ApproveAndMerge,
    Close,
    ResolveFinding { outcome: FindingOutcome },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum GateEvent {
    ManifestBuilt {
        head_sha: String,
        round: u8,
        #[serde(default)]
        reviewable_paths: Vec<String>,
        #[serde(default)]
        hunks_by_path: BTreeMap<String, Vec<HunkRange>>,
        #[serde(default)]
        auto_rereview: bool,
    },
    SubmissionJudged {
        head_sha: String,
        verdict: Verdict,
        decision: GateDecision,
        coverage_terminal: CoverageTerminal,
        #[serde(default)]
        findings: Vec<FindingRecord>,
        #[serde(default)]
        resolved_finding_ids: Vec<String>,
    },
    HeadUpdated {
        new_head_sha: String,
        #[serde(default)]
        touched_paths: Vec<String>,
    },
    HumanDecision {
        actor: String,
        record_ref: String,
        action: HumanAction,
        #[serde(default)]
        target_finding_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundState {
    pub stage: RoundStage,
    pub current_head_sha: Option<String>,
    pub manifest_head_sha: Option<String>,
    pub accepted_head_sha: Option<String>,
    pub round: u8,
    pub opened_rounds: u8,
    #[serde(default = "default_review_max_rounds")]
    pub max_rounds: u8,
    pub rejections_in_round: u8,
    #[serde(default)]
    pub reviewed_heads: Vec<String>,
    #[serde(default)]
    pub known_pr_paths: BTreeSet<String>,
    #[serde(default)]
    pub known_pr_hunks: BTreeMap<String, Vec<HunkRange>>,
    #[serde(default)]
    pub round1_paths: BTreeSet<String>,
    #[serde(default)]
    pub round1_added_lines: BTreeMap<String, BTreeSet<u32>>,
    #[serde(default)]
    pub open_findings: Vec<FindingRecord>,
    #[serde(default)]
    pub closed_findings: Vec<FindingRecord>,
    pub last_coverage_terminal: Option<CoverageTerminal>,
    pub cap_reached_needs_human: bool,
    pub terminal: Option<RoundTerminal>,
}

impl Default for RoundState {
    fn default() -> Self {
        Self {
            stage: RoundStage::Start,
            current_head_sha: None,
            manifest_head_sha: None,
            accepted_head_sha: None,
            round: 0,
            opened_rounds: 0,
            max_rounds: DEFAULT_REVIEW_ROUNDS,
            rejections_in_round: 0,
            reviewed_heads: Vec::new(),
            known_pr_paths: BTreeSet::new(),
            known_pr_hunks: BTreeMap::new(),
            round1_paths: BTreeSet::new(),
            round1_added_lines: BTreeMap::new(),
            open_findings: Vec::new(),
            closed_findings: Vec::new(),
            last_coverage_terminal: None,
            cap_reached_needs_human: false,
            terminal: None,
        }
    }
}

impl RoundState {
    pub fn with_max_rounds(max_rounds: u8) -> Result<Self, ReviewPolicyError> {
        let validated = validate_review_max_rounds(max_rounds)?;
        Ok(Self {
            max_rounds: validated,
            ..Self::default()
        })
    }

    pub fn is_line_in_prior_hunks(&self, path: &str, line: u32) -> bool {
        let norm = normalize_posix_path(path);
        self.known_pr_hunks
            .get(&norm)
            .is_some_and(|hunks| hunks.iter().any(|h| h.contains_new_line(line)))
    }

    pub fn is_line_in_round1_added(&self, path: &str, line: u32) -> bool {
        let norm = normalize_posix_path(path);
        self.round1_added_lines
            .get(&norm)
            .is_some_and(|lines| lines.contains(&line))
    }

    pub fn check_invariants(&self) -> Vec<&'static str> {
        let mut violations = Vec::new();
        if validate_review_max_rounds(self.max_rounds).is_err() {
            violations.push("I1: configured review max_rounds is outside 1..=3");
        }
        if is_review_round_exceeded(self.opened_rounds, self.max_rounds) {
            violations.push("I1: opened review rounds exceeded MAX_REVIEW_ROUNDS");
        }
        if self.stage == RoundStage::Accepted && self.accepted_head_sha != self.current_head_sha {
            violations.push("I2: accepted head does not match current head");
        }
        if self.round > self.opened_rounds {
            violations.push("I3: round counter exceeded opened_rounds");
        }
        if self.rejections_in_round > MAX_REJECTIONS_PER_ROUND {
            violations.push("I3: rejections_in_round exceeded MAX_REJECTIONS_PER_ROUND");
        }
        if (is_review_round_cap_reached(self.round, self.max_rounds)
            && self.stage == RoundStage::Revising)
            || (self.cap_reached_needs_human
                && !matches!(
                    self.stage,
                    RoundStage::NeedsHuman | RoundStage::Merged | RoundStage::Closed
                ))
        {
            violations.push("I4: post-cap review exited NeedsHuman without human decision");
        }
        if self.stage == RoundStage::Accepted
            && self.last_coverage_terminal != Some(CoverageTerminal::Complete)
        {
            violations.push("I5: Accepted state reached without Complete coverage");
        }
        if self
            .open_findings
            .iter()
            .any(|rec| rec.state != FindingState::Open)
        {
            violations.push("I9: open_findings contains a non-Open finding record");
        }
        if self.closed_findings.iter().any(violates_i9) {
            violations.push(
                "I9: blocking/major/security finding closed non-Fixed without reviewer acceptance or human decision",
            );
        }
        if self
            .closed_findings
            .iter()
            .any(|rec| rec.state != FindingState::Closed)
        {
            violations.push("I9: closed_findings contains a non-Closed finding record");
        }
        violations
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundFoldError {
    AlreadyTerminal(RoundStage),
    NeedsHumanRequiresHumanDecision,
    InvalidTransition {
        stage: RoundStage,
        event: &'static str,
    },
    InvariantViolation(&'static str),
}

impl fmt::Display for RoundFoldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyTerminal(stage) => {
                write!(f, "cannot apply event after terminal stage {stage:?}")
            }
            Self::NeedsHumanRequiresHumanDecision => {
                write!(f, "only a HumanDecision event may exit NeedsHuman")
            }
            Self::InvalidTransition { stage, event } => {
                write!(f, "invalid event {event} in stage {stage:?}")
            }
            Self::InvariantViolation(msg) => write!(f, "invariant violation: {msg}"),
        }
    }
}

impl std::error::Error for RoundFoldError {}

pub fn fold_rounds(events: &[GateEvent]) -> Result<RoundState, RoundFoldError> {
    fold_rounds_with_max_rounds(events, DEFAULT_REVIEW_ROUNDS)
}

pub fn fold_rounds_with_max_rounds(
    events: &[GateEvent],
    max_rounds: u8,
) -> Result<RoundState, RoundFoldError> {
    let mut state = RoundState::with_max_rounds(max_rounds).map_err(|_| {
        RoundFoldError::InvariantViolation("I1: configured review max_rounds is outside 1..=3")
    })?;
    for event in events {
        state = apply_round_event(&state, event)?;
    }
    Ok(state)
}

pub fn apply_round_event(
    state: &RoundState,
    event: &GateEvent,
) -> Result<RoundState, RoundFoldError> {
    if validate_review_max_rounds(state.max_rounds).is_err() {
        return Err(RoundFoldError::InvariantViolation(
            "I1: configured review max_rounds is outside 1..=3",
        ));
    }
    if matches!(state.stage, RoundStage::Merged | RoundStage::Closed) {
        return Err(RoundFoldError::AlreadyTerminal(state.stage));
    }

    if state.stage == RoundStage::NeedsHuman {
        return apply_human_in_needs_human(state, event);
    }

    let mut next = state.clone();

    match event {
        GateEvent::ManifestBuilt {
            head_sha,
            round,
            reviewable_paths,
            hunks_by_path,
            auto_rereview: _,
        } => {
            if state.stage == RoundStage::Reviewing {
                let refreshing_stale_manifest = state.current_head_sha.as_deref()
                    == Some(head_sha.as_str())
                    && state.manifest_head_sha.as_deref() != Some(head_sha.as_str())
                    && *round == state.round;
                if !refreshing_stale_manifest {
                    return Err(RoundFoldError::InvalidTransition {
                        stage: state.stage,
                        event: "manifest_built",
                    });
                }
                next.manifest_head_sha = Some(head_sha.clone());
                record_manifest_scope(&mut next, *round, true, reviewable_paths, hunks_by_path);
                return Ok(next);
            }

            if !matches!(
                state.stage,
                RoundStage::Start | RoundStage::Revising | RoundStage::Stale
            ) {
                return Err(RoundFoldError::InvalidTransition {
                    stage: state.stage,
                    event: "manifest_built",
                });
            }

            if let Some(current_head) = state.current_head_sha.as_deref()
                && current_head != head_sha.as_str()
            {
                return Err(RoundFoldError::InvalidTransition {
                    stage: state.stage,
                    event: "manifest_built_head_mismatch",
                });
            }

            if next_review_round_within(
                usize::from(state.opened_rounds.max(state.round)),
                state.max_rounds,
            )
            .is_none()
            {
                next.stage = RoundStage::NeedsHuman;
                next.manifest_head_sha = None;
                next.accepted_head_sha = None;
                next.rejections_in_round = 0;
                next.cap_reached_needs_human = true;
                next.terminal = Some(RoundTerminal::NeedsHuman);
                return Ok(next);
            }

            let expected_round = state.round.saturating_add(1);
            if *round != expected_round {
                return Err(RoundFoldError::InvalidTransition {
                    stage: state.stage,
                    event: "manifest_built_round_mismatch",
                });
            }

            next.stage = RoundStage::Reviewing;
            next.round = expected_round;
            next.opened_rounds = state.opened_rounds.saturating_add(1);
            next.rejections_in_round = 0;
            next.current_head_sha = Some(head_sha.clone());
            next.manifest_head_sha = Some(head_sha.clone());
            next.accepted_head_sha = None;
            next.terminal = None;
            record_manifest_scope(
                &mut next,
                expected_round,
                false,
                reviewable_paths,
                hunks_by_path,
            );
        }

        GateEvent::HeadUpdated {
            new_head_sha,
            touched_paths: _,
        } => {
            next.current_head_sha = Some(new_head_sha.clone());
            if state.stage == RoundStage::Accepted
                && state.accepted_head_sha.as_deref() != Some(new_head_sha.as_str())
            {
                next.stage = RoundStage::Stale;
                next.accepted_head_sha = None;
                next.terminal = None;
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
            if state.stage != RoundStage::Reviewing {
                return Err(RoundFoldError::InvalidTransition {
                    stage: state.stage,
                    event: "submission_judged",
                });
            }

            next.last_coverage_terminal = Some(*coverage_terminal);

            match decision {
                GateDecision::Reject => {
                    if state.manifest_head_sha.as_deref() != Some(head_sha.as_str())
                        && state.manifest_head_sha == state.current_head_sha
                    {
                        return Err(RoundFoldError::InvariantViolation(
                            "I2: rejected submission head does not match active manifest head",
                        ));
                    }
                    if state.rejections_in_round < MAX_REJECTIONS_PER_ROUND {
                        next.rejections_in_round = state.rejections_in_round.saturating_add(1);
                    } else {
                        next.stage = RoundStage::NeedsHuman;
                        next.rejections_in_round = 0;
                        next.manifest_head_sha = None;
                        next.last_coverage_terminal = Some(CoverageTerminal::Failed);
                        next.terminal = Some(RoundTerminal::NeedsHuman);
                        if is_review_round_cap_reached(state.round, state.max_rounds) {
                            next.cap_reached_needs_human = true;
                        }
                    }
                }
                GateDecision::NeedsHuman => {
                    next.stage = RoundStage::NeedsHuman;
                    next.rejections_in_round = 0;
                    next.manifest_head_sha = None;
                    next.terminal = Some(RoundTerminal::NeedsHuman);
                    if is_review_round_cap_reached(state.round, state.max_rounds) {
                        next.cap_reached_needs_human = true;
                    }
                }
                GateDecision::Accept => {
                    if state.manifest_head_sha != state.current_head_sha {
                        return Err(RoundFoldError::InvariantViolation(
                            "I2: cannot accept submission while manifest head differs from current head",
                        ));
                    }
                    if state.manifest_head_sha.as_deref() != Some(head_sha.as_str()) {
                        return Err(RoundFoldError::InvariantViolation(
                            "I2: accepted submission head does not match manifest head",
                        ));
                    }
                    apply_finding_updates(&mut next, findings, resolved_finding_ids, head_sha)?;
                    if next
                        .open_findings
                        .iter()
                        .any(|rec| rec.state != FindingState::Open)
                        || next.closed_findings.iter().any(violates_i9)
                        || next
                            .closed_findings
                            .iter()
                            .any(|rec| rec.state != FindingState::Closed)
                    {
                        return Err(RoundFoldError::InvariantViolation(
                            "I9: finding bucket state mismatch or closed blocking/major/security finding lacks valid outcome/closer",
                        ));
                    }
                    if !next.reviewed_heads.iter().any(|h| h == head_sha) {
                        next.reviewed_heads.push(head_sha.clone());
                    }

                    match verdict {
                        Verdict::Approve => {
                            if state.current_head_sha.as_deref() != Some(head_sha.as_str()) {
                                return Err(RoundFoldError::InvariantViolation(
                                    "I2: accepted Approve head does not match current head",
                                ));
                            }
                            if *coverage_terminal != CoverageTerminal::Complete {
                                return Err(RoundFoldError::InvariantViolation(
                                    "I5: cannot accept Approve without Complete coverage",
                                ));
                            }
                            if next
                                .open_findings
                                .iter()
                                .any(FindingRecord::blocks_approval_when_open)
                            {
                                return Err(RoundFoldError::InvariantViolation(
                                    "R9: Approve accepted with open blocking finding",
                                ));
                            }
                            next.stage = RoundStage::Accepted;
                            next.accepted_head_sha = Some(head_sha.clone());
                            next.manifest_head_sha = None;
                            next.rejections_in_round = 0;
                            next.terminal = Some(RoundTerminal::Accepted);
                        }
                        Verdict::RequestChanges => {
                            next.manifest_head_sha = None;
                            next.rejections_in_round = 0;
                            if is_review_round_cap_reached(state.round, state.max_rounds) {
                                next.stage = RoundStage::NeedsHuman;
                                next.cap_reached_needs_human = true;
                                next.terminal = Some(RoundTerminal::NeedsHuman);
                            } else {
                                next.stage = RoundStage::Revising;
                            }
                        }
                    }
                }
            }
        }

        GateEvent::HumanDecision {
            actor: _,
            record_ref,
            action,
            target_finding_id,
        } => match action {
            HumanAction::ApproveAndMerge => {
                if state.stage != RoundStage::Accepted {
                    return Err(RoundFoldError::InvalidTransition {
                        stage: state.stage,
                        event: "human_approve_and_merge",
                    });
                }
                next.stage = RoundStage::Merged;
                next.terminal = Some(RoundTerminal::Merged);
            }
            HumanAction::Close => {
                next.stage = RoundStage::Closed;
                next.terminal = Some(RoundTerminal::Closed);
            }
            HumanAction::ResolveFinding { outcome } => {
                resolve_finding_by_human(
                    &mut next,
                    target_finding_id.as_deref(),
                    *outcome,
                    record_ref,
                )?;
            }
        },
    }

    Ok(next)
}

fn record_manifest_scope(
    state: &mut RoundState,
    round: u8,
    is_refresh: bool,
    reviewable_paths: &[String],
    hunks_by_path: &BTreeMap<String, Vec<HunkRange>>,
) {
    if round == 1 && is_refresh {
        state.round1_paths.clear();
        state.round1_added_lines.clear();
    }
    for path in reviewable_paths {
        let norm = normalize_posix_path(path);
        if !norm.is_empty() {
            state.known_pr_paths.insert(norm.clone());
            if round == 1 {
                state.round1_paths.insert(norm);
            }
        }
    }
    for (path, hunks) in hunks_by_path {
        let norm = normalize_posix_path(path);
        if norm.is_empty() {
            continue;
        }
        state.known_pr_paths.insert(norm.clone());
        state
            .known_pr_hunks
            .entry(norm.clone())
            .or_default()
            .extend(hunks.iter().cloned());
        if round == 1 {
            state.round1_paths.insert(norm.clone());
            let entry = state.round1_added_lines.entry(norm).or_default();
            for hunk in hunks {
                if !hunk.new_lines.is_empty() {
                    for line in &hunk.new_lines {
                        if line.is_added {
                            entry.insert(line.line_no);
                        }
                    }
                } else if hunk.new_count > 0 {
                    let end = hunk.new_start.saturating_add(hunk.new_count);
                    for line_no in hunk.new_start..end {
                        entry.insert(line_no);
                    }
                }
            }
        }
    }
}

fn apply_human_in_needs_human(
    state: &RoundState,
    event: &GateEvent,
) -> Result<RoundState, RoundFoldError> {
    let GateEvent::HumanDecision {
        actor: _,
        record_ref,
        action,
        target_finding_id,
    } = event
    else {
        return Err(RoundFoldError::NeedsHumanRequiresHumanDecision);
    };

    let mut next = state.clone();
    match action {
        HumanAction::ApproveAndMerge => {
            next.stage = RoundStage::Merged;
            next.terminal = Some(RoundTerminal::Merged);
        }
        HumanAction::Close => {
            next.stage = RoundStage::Closed;
            next.terminal = Some(RoundTerminal::Closed);
        }
        HumanAction::ResolveFinding { outcome } => {
            resolve_finding_by_human(
                &mut next,
                target_finding_id.as_deref(),
                *outcome,
                record_ref,
            )?;
        }
    }
    Ok(next)
}

fn apply_finding_updates(
    state: &mut RoundState,
    findings: &[FindingRecord],
    resolved_finding_ids: &[String],
    head_sha: &str,
) -> Result<(), RoundFoldError> {
    let resolved_set: BTreeSet<&str> = resolved_finding_ids.iter().map(String::as_str).collect();
    let mut still_open = Vec::new();
    for mut rec in std::mem::take(&mut state.open_findings) {
        if resolved_set.contains(rec.finding_id.as_str()) {
            rec.state = FindingState::Closed;
            rec.outcome = Some(FindingOutcome::Fixed);
            rec.closed_by = Some(FindingCloser::Diff {
                head: head_sha.to_string(),
            });
            state.closed_findings.push(rec);
        } else {
            still_open.push(rec);
        }
    }
    state.open_findings = still_open;

    for incoming in findings {
        match incoming.state {
            FindingState::Open => {
                state
                    .closed_findings
                    .retain(|f| f.finding_id != incoming.finding_id);
                if let Some(existing) = state
                    .open_findings
                    .iter_mut()
                    .find(|f| f.finding_id == incoming.finding_id)
                {
                    if incoming.repeats > existing.repeats {
                        existing.repeats = incoming.repeats;
                    } else if incoming.first_round > existing.first_round {
                        existing.repeats = existing.repeats.saturating_add(1);
                    }
                    existing.corroborated_by =
                        existing.corroborated_by.max(incoming.corroborated_by);
                } else {
                    state.open_findings.push(incoming.clone());
                }
            }
            FindingState::Closed => {
                if violates_i9(incoming) {
                    return Err(RoundFoldError::InvariantViolation(
                        "I9: blocking/major/security finding closed without authorized closer or valid outcome",
                    ));
                }
                let existing_open = state
                    .open_findings
                    .iter()
                    .find(|f| f.finding_id == incoming.finding_id)
                    .cloned();

                if existing_open.is_none()
                    && let Some(existing) = state
                        .closed_findings
                        .iter_mut()
                        .find(|f| f.finding_id == incoming.finding_id)
                {
                    if incoming.outcome != existing.outcome
                        || incoming.closed_by != existing.closed_by
                    {
                        return Err(RoundFoldError::InvariantViolation(
                            "I9: cannot alter outcome or closer of an already-closed finding via SubmissionJudged",
                        ));
                    }
                    existing.repeats = existing.repeats.max(incoming.repeats);
                    existing.corroborated_by =
                        existing.corroborated_by.max(incoming.corroborated_by);
                    continue;
                }

                let mut effective = incoming.clone();
                if let Some(ref open_rec) = existing_open {
                    let existing_requires =
                        requires_closer_approval(open_rec.severity, open_rec.lens);
                    let incoming_requires =
                        requires_closer_approval(incoming.severity, incoming.lens);
                    if existing_requires && !incoming_requires {
                        return Err(RoundFoldError::InvariantViolation(
                            "I9: cannot downgrade blocking/major/security finding severity or lens on close",
                        ));
                    }
                    effective.severity = strictest_severity(open_rec.severity, incoming.severity);
                    if open_rec.lens == Lens::Security || incoming.lens == Lens::Security {
                        effective.lens = Lens::Security;
                    }
                    if violates_i9(&effective) {
                        return Err(RoundFoldError::InvariantViolation(
                            "I9: closing existing blocking/major/security finding requires authorized closer",
                        ));
                    }
                }

                if requires_closer_approval(effective.severity, effective.lens)
                    && !is_valid_submission_judged_closer(
                        effective.outcome,
                        effective.closed_by.as_ref(),
                        head_sha,
                        state.round,
                    )
                {
                    return Err(RoundFoldError::InvariantViolation(
                        "I9: SubmissionJudged may close blocking/major/security findings only via current-head Diff or current-round ReviewerAccepted",
                    ));
                }

                state
                    .open_findings
                    .retain(|f| f.finding_id != effective.finding_id);
                state
                    .closed_findings
                    .retain(|f| f.finding_id != effective.finding_id);
                state.closed_findings.push(effective);
            }
        }
    }
    Ok(())
}

fn is_valid_submission_judged_closer(
    outcome: Option<FindingOutcome>,
    closer: Option<&FindingCloser>,
    head_sha: &str,
    current_round: u8,
) -> bool {
    match (outcome, closer) {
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

fn strictest_severity(a: Severity, b: Severity) -> Severity {
    let rank = |s: Severity| match s {
        Severity::Blocking => 3u8,
        Severity::Major => 2u8,
        Severity::Minor => 1u8,
        Severity::PreExisting => 0u8,
    };
    if rank(a) >= rank(b) { a } else { b }
}

fn resolve_finding_by_human(
    state: &mut RoundState,
    target_id: Option<&str>,
    outcome: FindingOutcome,
    record_ref: &str,
) -> Result<(), RoundFoldError> {
    if record_ref.trim().is_empty() {
        return Err(RoundFoldError::InvalidTransition {
            stage: state.stage,
            event: "human_resolve_finding_blank_record_ref",
        });
    }
    let Some(id) = target_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(RoundFoldError::InvalidTransition {
            stage: state.stage,
            event: "human_resolve_finding_missing_target",
        });
    };
    let mut found = false;
    let mut remaining = Vec::new();
    for mut rec in std::mem::take(&mut state.open_findings) {
        if rec.finding_id == id {
            found = true;
            rec.state = FindingState::Closed;
            rec.outcome = Some(outcome);
            rec.closed_by = Some(FindingCloser::Human {
                record_ref: record_ref.to_string(),
            });
            state.closed_findings.push(rec);
        } else {
            remaining.push(rec);
        }
    }
    state.open_findings = remaining;
    if !found {
        return Err(RoundFoldError::InvalidTransition {
            stage: state.stage,
            event: "human_resolve_finding_unknown_target",
        });
    }
    Ok(())
}
