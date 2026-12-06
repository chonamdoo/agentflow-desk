use std::cmp::Ordering;
use std::collections::BTreeSet;

pub use af_review_gate::manifest::{DiffIntegrity, ReviewManifest};
use af_review_gate::manifest::{ItemDisposition, ManifestBuildInput, build_manifest};
pub use af_review_gate::policy::GatePolicy;
use serde::{Deserialize, Serialize};

use crate::events::CiStatus;
use crate::limits::{DEFAULT_PROTECTED_PATHS, FACTORY_INTAKE_LABEL, FactoryLimits};
use crate::state::{
    GateReport, HeldReason, IssueRef, ItemState, StageData, Timestamp, TrustKind, WorkType,
};
use crate::vision::{VisionProtectedPathError, parse_vision_protected_paths};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiCheckConclusion {
    Pending,
    Success,
    Neutral,
    Skipped,
    Failure,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiCheckRun {
    pub name: String,
    pub conclusion: CiCheckConclusion,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiSnapshot {
    pub checks: Vec<CiCheckRun>,
}

pub fn is_transient_start_code(code: &str) -> bool {
    matches!(code.trim(), "busy" | "on_hold" | "at_capacity")
}

pub fn is_trusted_author(author: &str, viewer_login: Option<&str>, limits: &FactoryLimits) -> bool {
    let candidate = author.trim();
    if candidate.is_empty() {
        return false;
    }
    if let Some(viewer) = viewer_login
        && !viewer.trim().is_empty()
        && viewer.trim().eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    limits
        .trusted_authors
        .iter()
        .any(|allowed| !allowed.trim().is_empty() && allowed.trim().eq_ignore_ascii_case(candidate))
}

pub fn is_issue_eligible_for_intake(issue: &IssueRef, factory_enabled_at: Timestamp) -> bool {
    if issue.created_at >= factory_enabled_at {
        return true;
    }
    issue
        .labels
        .iter()
        .any(|label| label.trim().eq_ignore_ascii_case(FACTORY_INTAKE_LABEL))
}

pub fn classify_by_labels(labels: &[String]) -> Option<WorkType> {
    for raw in labels {
        match raw.trim().to_ascii_lowercase().as_str() {
            "security" | "vulnerability" => return Some(WorkType::Security),
            "bug" | "defect" | "fix" => return Some(WorkType::Bug),
            "docs" | "documentation" => return Some(WorkType::Docs),
            "refactor" | "refactoring" => return Some(WorkType::Refactor),
            "feature" | "enhancement" => return Some(WorkType::Feature),
            "chore" | "maintenance" => return Some(WorkType::Chore),
            _ => {}
        }
    }
    None
}

fn build_policy_from_globs(
    vision_path: Option<&str>,
    limits: &FactoryLimits,
    extra_globs: &[String],
) -> GatePolicy {
    let mut policy_paths = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            policy_paths.push(trimmed.to_string());
        }
    };
    for glob in DEFAULT_PROTECTED_PATHS {
        push(glob);
    }
    if let Some(vision) = vision_path {
        push(vision);
    }
    for extra in &limits.protected_paths {
        push(extra);
    }
    for glob in extra_globs {
        push(glob);
    }
    GatePolicy {
        policy_paths,
        ..GatePolicy::default()
    }
}

pub fn build_protected_path_policy(
    vision_path: Option<&str>,
    limits: &FactoryLimits,
) -> GatePolicy {
    build_policy_from_globs(vision_path, limits, &[])
}

pub fn build_protected_path_policy_with_vision(
    vision_path: Option<&str>,
    vision_markdown: Option<&str>,
    limits: &FactoryLimits,
) -> Result<GatePolicy, VisionProtectedPathError> {
    let extra = match vision_markdown {
        Some(markdown) => parse_vision_protected_paths(markdown)?,
        None => Vec::new(),
    };
    Ok(build_policy_from_globs(vision_path, limits, &extra))
}

pub fn is_protected_path(path: &str, vision_path: Option<&str>, limits: &FactoryLimits) -> bool {
    build_protected_path_policy(vision_path, limits).is_policy_path(path)
}

pub fn is_protected_path_with_vision(
    path: &str,
    vision_path: Option<&str>,
    vision_markdown: Option<&str>,
    limits: &FactoryLimits,
) -> Result<bool, VisionProtectedPathError> {
    Ok(
        build_protected_path_policy_with_vision(vision_path, vision_markdown, limits)?
            .is_policy_path(path),
    )
}

pub fn check_protected_paths(
    diff_text: &str,
    vision_path: Option<&str>,
    vision_markdown: Option<&str>,
    limits: &FactoryLimits,
) -> Result<Vec<String>, VisionProtectedPathError> {
    let default_policy = GatePolicy::default();
    let report = evaluate_gates_with_vision(
        &GateEvalInput {
            base_sha: "base",
            head_sha: "head",
            diff_text,
            expected_paths: None,
            diff_truncated: false,
            vision_path,
            limits,
            gate_policy: &default_policy,
            comment_policy_violations: 0,
            comment_policy_summary: &[],
        },
        vision_markdown,
    )?;
    Ok(report.protected_paths)
}

pub struct GateEvalInput<'a> {
    pub base_sha: &'a str,
    pub head_sha: &'a str,
    pub diff_text: &'a str,
    pub expected_paths: Option<&'a [String]>,
    pub diff_truncated: bool,
    pub vision_path: Option<&'a str>,
    pub limits: &'a FactoryLimits,
    pub gate_policy: &'a GatePolicy,
    pub comment_policy_violations: u32,
    pub comment_policy_summary: &'a [String],
}

pub fn evaluate_gates(input: &GateEvalInput<'_>) -> GateReport {
    evaluate_gates_with_manifest(input).0
}

pub fn evaluate_gates_with_manifest(input: &GateEvalInput<'_>) -> (GateReport, ReviewManifest) {
    let protected_policy = build_protected_path_policy(input.vision_path, input.limits);
    evaluate_gates_with_policy(input, &protected_policy)
}

pub fn evaluate_gates_with_vision(
    input: &GateEvalInput<'_>,
    vision_markdown: Option<&str>,
) -> Result<GateReport, VisionProtectedPathError> {
    Ok(evaluate_gates_with_vision_and_manifest(input, vision_markdown)?.0)
}

pub fn evaluate_gates_with_vision_and_manifest(
    input: &GateEvalInput<'_>,
    vision_markdown: Option<&str>,
) -> Result<(GateReport, ReviewManifest), VisionProtectedPathError> {
    let protected_policy =
        build_protected_path_policy_with_vision(input.vision_path, vision_markdown, input.limits)?;
    Ok(evaluate_gates_with_policy(input, &protected_policy))
}

fn evaluate_gates_with_policy(
    input: &GateEvalInput<'_>,
    protected_policy: &GatePolicy,
) -> (GateReport, ReviewManifest) {
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: input.base_sha,
        head_sha: input.head_sha,
        range_base_sha: input.base_sha,
        round: 1,
        diff_text: input.diff_text,
        expected_paths: input.expected_paths,
        diff_truncated: input.diff_truncated,
        policy: input.gate_policy,
        policy_sha256: None,
    });

    let mut protected_set = BTreeSet::new();
    let mut reviewable_lines = 0u32;
    let mut reviewable_files = 0u32;

    for item in &manifest.items {
        if protected_policy.is_policy_path(&item.path) {
            protected_set.insert(item.path.clone());
        }
        if let Some(old_path) = item.old_path.as_deref()
            && protected_policy.is_policy_path(old_path)
        {
            protected_set.insert(old_path.to_string());
        }
        if matches!(item.disposition, ItemDisposition::Reviewable) {
            reviewable_files = reviewable_files.saturating_add(1);
            reviewable_lines = reviewable_lines
                .saturating_add(item.added)
                .saturating_add(item.removed);
        }
    }

    let protected_paths: Vec<String> = protected_set.into_iter().collect();
    let too_large = reviewable_lines > input.limits.max_reviewable_lines
        || reviewable_files > input.limits.max_reviewable_files;

    let failure_reason = if !protected_paths.is_empty() {
        Some(HeldReason::ProtectedPath)
    } else if manifest.integrity != DiffIntegrity::Complete {
        Some(HeldReason::DiffIncomplete)
    } else if too_large {
        Some(HeldReason::TooLarge)
    } else if input.comment_policy_violations > 0 {
        Some(HeldReason::CommentPolicy)
    } else {
        None
    };

    let report = GateReport {
        passed: failure_reason.is_none(),
        head_sha: input.head_sha.to_string(),
        reviewable_lines,
        reviewable_files,
        protected_paths,
        diff_integrity: manifest.integrity,
        failure_reason,
        comment_policy_violations: input.comment_policy_violations,
        comment_policy_summary: input.comment_policy_summary.to_vec(),
    };
    (report, manifest)
}

pub fn evaluate_ci(
    ci: &CiSnapshot,
    ci_wait_since: Timestamp,
    now: Timestamp,
    limits: &FactoryLimits,
) -> CiStatus {
    if ci.checks.iter().any(|check| {
        matches!(
            check.conclusion,
            CiCheckConclusion::Failure | CiCheckConclusion::Cancelled | CiCheckConclusion::TimedOut
        )
    }) {
        return CiStatus::Red;
    }
    if ci.checks.is_empty() {
        let elapsed = now.saturating_sub(ci_wait_since);
        let grace = i64::try_from(limits.ci_grace_seconds).unwrap_or(i64::MAX);
        if elapsed >= grace {
            return CiStatus::NoneAfterGrace;
        }
        return CiStatus::Pending;
    }
    if ci.checks.iter().all(|check| {
        matches!(
            check.conclusion,
            CiCheckConclusion::Success | CiCheckConclusion::Neutral | CiCheckConclusion::Skipped
        )
    }) {
        return CiStatus::Green;
    }
    CiStatus::Pending
}

pub fn counts_as_consecutive_failure(state: &ItemState) -> bool {
    matches!(
        &state.data,
        StageData::Failed { .. }
            | StageData::Held {
                reason: HeldReason::CiRed,
                ..
            }
    )
}

pub fn sort_queued_items<'a>(items: &'a [ItemState]) -> Vec<&'a ItemState> {
    let mut queued: Vec<&'a ItemState> = items
        .iter()
        .filter(|item| {
            matches!(
                item.data,
                StageData::Queued {
                    resume_required: false,
                    ..
                }
            )
        })
        .collect();
    queued.sort_by(|a, b| compare_queued_priority(a, b));
    queued
}

fn compare_queued_priority(a: &ItemState, b: &ItemState) -> Ordering {
    let rank = |trust: Option<TrustKind>| match trust {
        Some(TrustKind::Admitted) => 0u8,
        Some(TrustKind::Trusted) => 1u8,
        None => 2u8,
    };
    rank(a.trust)
        .cmp(&rank(b.trust))
        .then_with(|| a.issue.created_at.cmp(&b.issue.created_at))
        .then_with(|| a.issue.number.cmp(&b.issue.number))
}
