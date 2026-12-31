use std::collections::{BTreeMap, BTreeSet};

use af_diff_text::glob::normalize_posix_path;
use serde::{Deserialize, Serialize};

use crate::manifest::ReviewManifest;
use crate::position::PositionOutcome;
use crate::rounds::RoundState;
use crate::submission::{
    Finding, FindingAge, FindingCloser, FindingKind, FindingOutcome, FindingRecord,
    FindingResponse, FindingState, Lens, ReviewSubmission, Severity, Side, compute_finding_id,
};

pub fn requires_closer_approval(severity: Severity, lens: Lens) -> bool {
    matches!(severity, Severity::Blocking | Severity::Major) || lens == Lens::Security
}

pub fn is_non_defect_kind(kind: FindingKind) -> bool {
    matches!(
        kind,
        FindingKind::Style | FindingKind::Diagnostic | FindingKind::Cleanup
    )
}

pub fn is_non_defect_blocking(finding: &Finding) -> bool {
    is_non_defect_kind(finding.kind) && finding.is_blocking_severity()
}

pub fn has_valid_closer_metadata(closer: &FindingCloser) -> bool {
    match closer {
        FindingCloser::Diff { head } => !head.trim().is_empty(),
        FindingCloser::ReviewerAccepted { round } => *round >= 1,
        FindingCloser::Human { record_ref } => !record_ref.trim().is_empty(),
        FindingCloser::Author => true,
    }
}

pub fn violates_i9(rec: &FindingRecord) -> bool {
    if rec.state != FindingState::Closed || !requires_closer_approval(rec.severity, rec.lens) {
        return false;
    }
    let Some(closer) = rec.closed_by.as_ref() else {
        return true;
    };
    if !has_valid_closer_metadata(closer) {
        return true;
    }
    match rec.outcome {
        Some(FindingOutcome::Fixed) => !matches!(
            closer,
            FindingCloser::Diff { .. } | FindingCloser::Human { .. }
        ),
        Some(
            FindingOutcome::ReviewerWrong
            | FindingOutcome::Intentional
            | FindingOutcome::NotWorthFixing,
        ) => !matches!(
            closer,
            FindingCloser::ReviewerAccepted { .. } | FindingCloser::Human { .. }
        ),
        None => true,
    }
}

pub fn compute_finding_age(
    manifest: &ReviewManifest,
    finding: &Finding,
    outcome: &PositionOutcome,
    round_state: &RoundState,
) -> FindingAge {
    let resolved_path = finding
        .path
        .as_deref()
        .map(normalize_posix_path)
        .filter(|p| !p.is_empty());

    match outcome {
        PositionOutcome::InHunk { path, line } | PositionOutcome::Relocated { path, line } => {
            if is_line_added_in_manifest(manifest, path, *line) {
                return FindingAge::NewSinceLastReview;
            }
            if manifest.round >= 2 && round_state.is_line_in_round1_added(path, *line) {
                return FindingAge::PresentAtFirstReview;
            }
            FindingAge::PreExisting
        }
        PositionOutcome::InFile { .. } => FindingAge::NewSinceLastReview,
        PositionOutcome::Ungrounded { .. } => {
            if manifest.round >= 2
                && let Some(path) = resolved_path.as_deref()
            {
                if let Some(line) = finding.line
                    && round_state.is_line_in_round1_added(path, line)
                {
                    return FindingAge::PresentAtFirstReview;
                }
                if finding.line.is_none() && round_state.round1_paths.contains(path) {
                    return FindingAge::PresentAtFirstReview;
                }
            }
            FindingAge::PreExisting
        }
    }
}

fn is_line_added_in_manifest(manifest: &ReviewManifest, path: &str, line: u32) -> bool {
    let Some(item) = manifest.item_by_path(path) else {
        return false;
    };
    for hunk in &item.hunks {
        if !hunk.new_lines.is_empty() {
            if let Some(entry) = hunk.new_lines.iter().find(|entry| entry.line_no == line) {
                return entry.is_added;
            }
        } else if hunk.contains_new_line(line) {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurrentFindingDisposition {
    OpenNew(FindingRecord),
    RepeatClosed { finding_id: String, repeats: u8 },
    ReopenFixed(FindingRecord),
}

pub fn classify_current_finding(
    finding: &Finding,
    finding_id: &str,
    normalized_path: Option<String>,
    round: u8,
    age: FindingAge,
    prior_closed: &BTreeMap<&str, &FindingRecord>,
    check_repeat_findings: bool,
) -> CurrentFindingDisposition {
    if round >= 2
        && let Some(closed) = prior_closed.get(finding_id)
        && closed.state == FindingState::Closed
    {
        let next_repeats = closed.repeats.saturating_add(1);
        if closed.outcome == Some(FindingOutcome::Fixed) {
            return CurrentFindingDisposition::ReopenFixed(FindingRecord {
                finding_id: finding_id.to_string(),
                path: normalized_path.or_else(|| closed.path.clone()),
                severity: finding.severity,
                kind: finding.kind,
                lens: finding.lens,
                first_round: closed.first_round,
                age,
                corroborated_by: 0,
                state: FindingState::Open,
                outcome: None,
                closed_by: None,
                reason_sha256: None,
                repeats: next_repeats,
            });
        }
        if check_repeat_findings {
            return CurrentFindingDisposition::RepeatClosed {
                finding_id: finding_id.to_string(),
                repeats: next_repeats,
            };
        }
    }

    CurrentFindingDisposition::OpenNew(FindingRecord {
        finding_id: finding_id.to_string(),
        path: normalized_path,
        severity: finding.severity,
        kind: finding.kind,
        lens: finding.lens,
        first_round: round,
        age,
        corroborated_by: 0,
        state: FindingState::Open,
        outcome: None,
        closed_by: None,
        reason_sha256: None,
        repeats: 0,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorAuditOutcome {
    pub records: Vec<FindingRecord>,
    pub unresolved_ids: Vec<String>,
    pub author_self_close_blocked_ids: Vec<String>,
}

pub fn evaluate_prior_findings(
    manifest: &ReviewManifest,
    responses: &[FindingResponse],
    current_finding_ids: &BTreeSet<String>,
    open_current_ids: &BTreeSet<String>,
    repeat_increments: &BTreeMap<String, u8>,
    round_state: &RoundState,
    check_author_self_close: bool,
) -> PriorAuditOutcome {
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

    let response_map = merge_finding_responses(responses);

    let mut records =
        Vec::with_capacity(round_state.open_findings.len() + round_state.closed_findings.len());
    let mut unresolved_ids = Vec::new();
    let mut author_self_close_blocked_ids = Vec::new();

    for prior in &round_state.open_findings {
        let mut rec = prior.clone();

        if rec.state == FindingState::Closed && violates_i9(&rec) && check_author_self_close {
            rec.state = FindingState::Open;
            rec.outcome = None;
            rec.closed_by = None;
            rec.reason_sha256 = None;
            push_unique(&mut author_self_close_blocked_ids, rec.finding_id.clone());
        }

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
            } else if !re_raised && let Some(resp) = response_map.get(rec.finding_id.as_str()) {
                apply_response_to_open_record(
                    &mut rec,
                    resp,
                    manifest.round,
                    check_author_self_close,
                    &mut author_self_close_blocked_ids,
                );
            } else if re_raised && manifest.round > rec.first_round {
                rec.repeats = rec.repeats.saturating_add(1);
            }
        }

        if rec.blocks_approval_when_open() {
            push_unique(&mut unresolved_ids, rec.finding_id.clone());
        }
        records.push(rec);
    }

    for prior in &round_state.closed_findings {
        if open_current_ids.contains(&prior.finding_id) {
            continue;
        }
        let mut rec = prior.clone();
        if let Some(&new_repeats) = repeat_increments.get(&rec.finding_id) {
            rec.repeats = rec.repeats.max(new_repeats);
        }
        if violates_i9(&rec) && check_author_self_close {
            rec.state = FindingState::Open;
            rec.outcome = None;
            rec.closed_by = None;
            rec.reason_sha256 = None;
            push_unique(&mut author_self_close_blocked_ids, rec.finding_id.clone());
        }
        if rec.blocks_approval_when_open() {
            push_unique(&mut unresolved_ids, rec.finding_id.clone());
        }
        records.push(rec);
    }

    PriorAuditOutcome {
        records,
        unresolved_ids,
        author_self_close_blocked_ids,
    }
}

fn push_unique(items: &mut Vec<String>, value: String) {
    if !items.iter().any(|existing| existing == &value) {
        items.push(value);
    }
}

fn merge_finding_responses<'a>(
    responses: &'a [FindingResponse],
) -> BTreeMap<&'a str, FindingResponse> {
    let mut merged: BTreeMap<&'a str, FindingResponse> = BTreeMap::new();
    for resp in responses {
        merged
            .entry(resp.finding_id.as_str())
            .and_modify(|existing| {
                let merged_accepted = existing.accepted && resp.accepted;
                let merged_outcome = if existing.outcome == Some(FindingOutcome::Fixed)
                    || resp.outcome == Some(FindingOutcome::Fixed)
                {
                    Some(FindingOutcome::Fixed)
                } else if !existing.accepted && resp.accepted {
                    existing.outcome.or(resp.outcome)
                } else if existing.accepted && !resp.accepted {
                    resp.outcome.or(existing.outcome)
                } else {
                    existing.outcome.or(resp.outcome)
                };
                let existing_has_reason = existing
                    .reason_sha256
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
                let resp_has_reason = resp
                    .reason_sha256
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
                let merged_reason = if !merged_accepted {
                    if existing_has_reason && resp_has_reason {
                        existing
                            .reason_sha256
                            .clone()
                            .or_else(|| resp.reason_sha256.clone())
                    } else {
                        None
                    }
                } else {
                    existing
                        .reason_sha256
                        .clone()
                        .or_else(|| resp.reason_sha256.clone())
                };
                existing.accepted = merged_accepted;
                existing.outcome = merged_outcome;
                existing.reason_sha256 = merged_reason;
            })
            .or_insert_with(|| resp.clone());
    }
    merged
}

fn apply_response_to_open_record(
    rec: &mut FindingRecord,
    resp: &FindingResponse,
    round: u8,
    check_author_self_close: bool,
    author_self_close_blocked_ids: &mut Vec<String>,
) {
    if resp.outcome == Some(FindingOutcome::Fixed) {
        return;
    }

    if resp.accepted {
        rec.state = FindingState::Closed;
        rec.outcome = resp.outcome.or(Some(FindingOutcome::Intentional));
        rec.closed_by = Some(FindingCloser::ReviewerAccepted { round });
        rec.reason_sha256 = resp.reason_sha256.clone();
        return;
    }

    let Some(outcome) = resp.outcome else {
        return;
    };

    if !rec.requires_closer_approval() {
        let has_reason = resp
            .reason_sha256
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if has_reason {
            rec.state = FindingState::Closed;
            rec.outcome = Some(outcome);
            rec.closed_by = Some(FindingCloser::Author);
            rec.reason_sha256 = resp.reason_sha256.clone();
        }
        return;
    }

    if check_author_self_close {
        push_unique(author_self_close_blocked_ids, rec.finding_id.clone());
    } else {
        rec.state = FindingState::Closed;
        rec.outcome = Some(outcome);
        rec.closed_by = Some(FindingCloser::Author);
        rec.reason_sha256 = resp.reason_sha256.clone();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineSpan {
    pub start: u32,
    pub end: u32,
}

impl LineSpan {
    pub fn new(start: u32, end: u32) -> Self {
        if start <= end {
            Self { start, end }
        } else {
            Self {
                start: end,
                end: start,
            }
        }
    }

    pub fn overlaps(&self, other: &Self, tolerance: u32) -> bool {
        self.start <= other.end.saturating_add(tolerance)
            && other.start <= self.end.saturating_add(tolerance)
    }
}

pub fn finding_line_span(finding: &Finding) -> Option<LineSpan> {
    let start = finding.line?;
    let line_count = snippet_line_count(finding.snippet.as_deref());
    let end = start.saturating_add(line_count.saturating_sub(1));
    Some(LineSpan::new(start, end))
}

fn snippet_line_count(snippet: Option<&str>) -> u32 {
    let Some(raw) = snippet else {
        return 1;
    };
    let mut lines: Vec<&str> = raw.lines().map(str::trim).collect();
    while lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    u32::try_from(lines.len().max(1)).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorroborationSummary {
    pub per_submission_counts: Vec<Vec<u8>>,
    pub counts_by_finding_id: BTreeMap<String, u8>,
    pub dual_agreed_findings: usize,
    pub single_reviewer_findings: usize,
}

struct IndexedFinding {
    finding_id: String,
    path: Option<String>,
    side: Side,
    span: Option<LineSpan>,
}

pub fn corroborate_dual_submissions(
    first: &ReviewSubmission,
    second: &ReviewSubmission,
    line_tolerance: u32,
) -> CorroborationSummary {
    corroborate_submissions(&[first, second], line_tolerance)
}

pub fn corroborate_submissions(
    submissions: &[&ReviewSubmission],
    line_tolerance: u32,
) -> CorroborationSummary {
    let indexed: Vec<Vec<IndexedFinding>> = submissions
        .iter()
        .map(|sub| {
            sub.findings
                .iter()
                .map(|finding| IndexedFinding {
                    finding_id: compute_finding_id(finding),
                    path: finding
                        .path
                        .as_deref()
                        .map(normalize_posix_path)
                        .filter(|p| !p.is_empty()),
                    side: finding.side,
                    span: finding_line_span(finding),
                })
                .collect()
        })
        .collect();

    let mut per_submission_counts = Vec::with_capacity(submissions.len());
    let mut counts_by_finding_id: BTreeMap<String, u8> = BTreeMap::new();

    for (i, sub_i) in submissions.iter().enumerate() {
        let key_i = sub_i.reviewer.corroboration_key();
        let mut counts = Vec::with_capacity(indexed[i].len());
        for entry_i in &indexed[i] {
            let mut count = 0u8;
            if let (Some(path_i), Some(span_i)) = (entry_i.path.as_deref(), entry_i.span) {
                let mut matched_keys: Vec<(String, String)> = Vec::new();
                for (j, sub_j) in submissions.iter().enumerate() {
                    if i == j || sub_j.round != sub_i.round || sub_j.head_sha != sub_i.head_sha {
                        continue;
                    }
                    let key_j = sub_j.reviewer.corroboration_key();
                    if key_j == key_i || matched_keys.contains(&key_j) {
                        continue;
                    }
                    let corroborated = indexed[j].iter().any(|entry_j| {
                        entry_j.side == entry_i.side
                            && entry_j.path.as_deref() == Some(path_i)
                            && entry_j
                                .span
                                .is_some_and(|span_j| span_i.overlaps(&span_j, line_tolerance))
                    });
                    if corroborated {
                        matched_keys.push(key_j);
                        count = count.saturating_add(1);
                    }
                }
            }
            counts.push(count);
            counts_by_finding_id
                .entry(entry_i.finding_id.clone())
                .and_modify(|existing| *existing = (*existing).max(count))
                .or_insert(count);
        }
        per_submission_counts.push(counts);
    }

    let dual_agreed_findings = counts_by_finding_id.values().filter(|&&c| c >= 1).count();
    let single_reviewer_findings = counts_by_finding_id.values().filter(|&&c| c == 0).count();

    CorroborationSummary {
        per_submission_counts,
        counts_by_finding_id,
        dual_agreed_findings,
        single_reviewer_findings,
    }
}

pub fn apply_corroboration(records: &mut [FindingRecord], summary: &CorroborationSummary) {
    for rec in records {
        if let Some(&count) = summary.counts_by_finding_id.get(&rec.finding_id) {
            rec.corroborated_by = rec.corroborated_by.max(count);
        }
    }
}
