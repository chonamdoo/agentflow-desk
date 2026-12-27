use crate::p256_verify::verify_p256_der_signature;
use af_review_gate::{
    readiness::{Target, private_directory},
    sha256_hex,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

const MAX_POLICY_BYTES: usize = 16_384;
const MAX_PROOF_BYTES: usize = 16_384;
const MAX_RECEIPT_BYTES: usize = 8_192;
const MAX_CHECKPOINT_BYTES: usize = 16_384;
const MAX_FLOOR_BYTES: usize = 16_384;
const MAX_HISTORY_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROOF_AGE_SECS: i64 = 86_400;
const MAX_EXECUTION_ATTEMPTS: usize = 2;
const MAX_TOTAL_EXECUTIONS: usize = 12;
const HISTORY_SCHEMA: &str = "af-local-review-history/2";
const CHECKPOINT_SCHEMA: &str = "af-local-review-checkpoint/1";
const FLOOR_SCHEMA: &str = "af-local-review-floor/1";
const RECEIPT_SCHEMA: &str = "af-local-readiness/1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    repo: String,
    branch: String,
    key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    repo: String,
    pr: u64,
    branch: String,
    base: String,
    issued: i64,
    round: u8,
    receipt: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptTargetBinding {
    project: String,
    run: String,
    head: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptReviewsBinding {
    head: String,
    manifest: String,
    submissions: [String; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptBinding {
    schema: String,
    target: ReceiptTargetBinding,
    regressions: usize,
    reviews: ReceiptReviewsBinding,
    report: String,
    checksum: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryCheckpoint {
    schema: String,
    project: String,
    repo: String,
    branch: String,
    number: u64,
    revision: u64,
    history_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryFloor {
    schema: String,
    number: u64,
    revision: u64,
    history_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum HistoryOutcome {
    Incomplete,
    ChangesRequested,
    NeedsHuman,
    InfraHumanReviewRequired,
    VerificationFailed,
    Passed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExecutionFailureReason {
    SpawnFailed,
    Timeout,
    NonzeroExit,
    TerminatedBySignal,
    OutputLimit,
    MalformedJson,
    IncompleteJson,
    InvalidVerdict,
    InvalidFinding,
    HeadMismatch,
    MergeBaseMismatch,
    ManifestMismatch,
    RoundMismatch,
    Interrupted,
    TargetChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AttemptState {
    Reserved,
    Responded,
    Failed,
}

#[derive(Deserialize)]
struct HistoryFinding {
    severity: String,
    path: String,
    line: u64,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryAttempt {
    attempt: usize,
    session: String,
    generation: u64,
    head: String,
    #[serde(rename = "mergeBase")]
    merge_base: String,
    manifest: String,
    started: i64,
    finished: Option<i64>,
    state: AttemptState,
    verdict: Option<String>,
    raw_sha256: Option<String>,
    findings: Option<Vec<HistoryFinding>>,
    reason: Option<ExecutionFailureReason>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryReviewer {
    slot: u8,
    provider: String,
    model: String,
    attempts: Vec<HistoryAttempt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryInfraHold {
    slot: u8,
    attempt: usize,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryLegacy {
    envelope: Envelope,
    #[serde(rename = "consumedRounds")]
    consumed_rounds: usize,
    #[serde(rename = "incompleteRecords")]
    incomplete_records: usize,
    #[serde(rename = "completedExecutions")]
    completed_executions: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryRound {
    round: u8,
    head: String,
    #[serde(rename = "mergeBase")]
    merge_base: String,
    manifest: String,
    generation: u64,
    paths: Vec<String>,
    started: i64,
    finished: Option<i64>,
    outcome: HistoryOutcome,
    #[serde(rename = "changesSeen")]
    changes_seen: Option<bool>,
    #[serde(rename = "legacyReserved")]
    legacy_reserved: Option<usize>,
    #[serde(rename = "legacyApproved")]
    legacy_approved: Option<bool>,
    approvals: Option<Vec<Value>>,
    #[serde(rename = "infraHold")]
    infra_hold: Option<HistoryInfraHold>,
    #[serde(rename = "receiptBase")]
    receipt_base: Option<String>,
    receipts: Option<BTreeMap<String, String>>,
    #[serde(rename = "receiptDigest")]
    receipt_digest: Option<String>,
    regressions: Option<usize>,
    reviewers: Vec<HistoryReviewer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewHistory {
    schema: String,
    number: u64,
    project: String,
    repo: String,
    branch: String,
    revision: u64,
    rounds: Vec<HistoryRound>,
    legacy: Option<HistoryLegacy>,
}

struct LegacySummary {
    consumed_rounds: usize,
    incomplete_records: usize,
    last_entry: Option<Value>,
}

const MAX_FINDINGS_IN_FEEDBACK: usize = 20;
const MAX_FINDING_LINE_CHARS: usize = 400;
const MAX_FINDINGS_TOTAL_CHARS: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LessonFinding {
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReviewRejectionSummary {
    pub round: u8,
    pub outcome: &'static str,
    pub head_sha: String,
    pub base_sha: String,
    pub manifest_sha256: String,
    pub findings: Vec<String>,
    pub lesson_findings: Vec<LessonFinding>,
}

pub(super) struct Observation {
    pub repo: String,
    pub pr: u64,
    pub base: Option<(String, String)>,
    pub now: i64,
    pub history_dir: Option<PathBuf>,
}

pub(super) fn resolve_project_history_dir(
    project_id: &str,
    history_root: Option<&Path>,
) -> Option<PathBuf> {
    let digest = sha256_hex(project_id.as_bytes());
    if let Some(root) = history_root {
        return Some(root.join(digest));
    }
    let home = std::env::var_os("HOME")?;
    let home_path = PathBuf::from(home);
    if !home_path.is_absolute() {
        return None;
    }
    Some(
        home_path
            .join(".local")
            .join("state")
            .join("agent-flow")
            .join("afdesk")
            .join(digest),
    )
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_hex40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_bounded(
    path: &Path,
    max_bytes: usize,
    missing_err: &'static str,
    invalid_err: &'static str,
    unreadable_err: &'static str,
    oversized_err: &'static str,
) -> Result<Vec<u8>, &'static str> {
    let meta = path.symlink_metadata().map_err(|_| missing_err)?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return Err(invalid_err);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((max_bytes + 1) as u64).read_to_end(&mut bytes))
        .map_err(|_| unreadable_err)?;
    if bytes.len() > max_bytes {
        return Err(oversized_err);
    }
    Ok(bytes)
}

fn read_optional_in_private_dir(
    dir: &Path,
    repo: &Path,
    file_name: &str,
    max_bytes: usize,
    invalid_err: &'static str,
) -> Result<Option<(PathBuf, Vec<u8>)>, &'static str> {
    match dir.symlink_metadata() {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(invalid_err),
    }
    let checked_dir = private_directory(dir, repo)?;
    let path = checked_dir.join(file_name);
    match path.symlink_metadata() {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(invalid_err),
    }
    let bytes = read_bounded(
        &path,
        max_bytes,
        invalid_err,
        invalid_err,
        invalid_err,
        invalid_err,
    )?;
    Ok(Some((path, bytes)))
}

fn read_proof(path: &Path) -> Result<Vec<u8>, &'static str> {
    read_bounded(
        path,
        MAX_PROOF_BYTES,
        "missing_proof",
        "invalid_proof_file",
        "unreadable_proof",
        "oversized_proof",
    )
}

fn verify_envelope(key: &str, envelope: &Envelope) -> Result<(), &'static str> {
    verify_p256_der_signature(key, envelope.payload.as_bytes(), &envelope.signature)
        .map_err(|_| "invalid_signature")
}

fn envelope_digest(envelope: &Envelope) -> Result<String, &'static str> {
    serde_json::to_vec(envelope)
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|_| "invalid_envelope")
}

fn receipt_id(envelope: &Envelope) -> Result<String, &'static str> {
    serde_json::to_vec(&[&envelope.payload, &envelope.signature])
        .map(|bytes| sha256_hex(&bytes))
        .map_err(|_| "invalid_envelope")
}

fn has_effective_changes(verdict: &str, findings: &[HistoryFinding]) -> bool {
    verdict == "request_changes"
        || findings
            .iter()
            .any(|f| f.severity == "blocking" || f.severity == "major")
}

fn valid_finding(f: &HistoryFinding) -> bool {
    matches!(f.severity.as_str(), "blocking" | "major" | "minor")
        && !f.path.is_empty()
        && f.line >= 1
        && !f.message.is_empty()
}

fn slot_charged_count(round: &HistoryRound, slot: usize) -> usize {
    round.reviewers[slot].attempts.len() + round.legacy_reserved.unwrap_or(0)
}

fn current_response_for_slot(
    round: &HistoryRound,
    slot: usize,
) -> Result<Option<&HistoryAttempt>, &'static str> {
    let mut found: Option<&HistoryAttempt> = None;
    for attempt in &round.reviewers[slot].attempts {
        if attempt.state == AttemptState::Responded
            && attempt.generation == round.generation
            && attempt.head == round.head
            && attempt.merge_base == round.merge_base
            && attempt.manifest == round.manifest
        {
            if found.is_some() {
                return Err("invalid_history");
            }
            found = Some(attempt);
        }
    }
    Ok(found)
}

fn inspect_legacy_payload(
    payload: &Value,
    expected_pr: u64,
) -> Result<LegacySummary, &'static str> {
    let obj = payload.as_object().ok_or("invalid_history")?;
    if obj.get("number").and_then(Value::as_u64) != Some(expected_pr) {
        return Err("invalid_history");
    }
    let attempts = obj
        .get("attempts")
        .and_then(Value::as_array)
        .ok_or("invalid_history")?;
    let mut consumed_rounds = 0usize;
    let mut incomplete_records = 0usize;
    for entry in attempts {
        let map = entry.as_object().ok_or("invalid_history")?;
        let reviewed = map
            .get("reviewed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let outcome = map.get("outcome").and_then(Value::as_str);
        let has_approvals = map
            .get("approvals")
            .is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
        if reviewed || outcome == Some("passed") {
            consumed_rounds += 1;
        } else if !has_approvals {
            incomplete_records += 1;
        }
    }
    Ok(LegacySummary {
        consumed_rounds,
        incomplete_records,
        last_entry: attempts.last().cloned(),
    })
}

fn validate_history(
    history: &ReviewHistory,
    expected_pr: u64,
    expected_project: &str,
    expected_repo: &str,
    expected_branch: &str,
    policy_key: &str,
) -> Result<Option<LegacySummary>, &'static str> {
    if history.schema != HISTORY_SCHEMA
        || history.number != expected_pr
        || history.project != expected_project
        || history.repo != expected_repo
        || history.branch != expected_branch
        || history.project.is_empty()
        || history.repo.is_empty()
        || history.branch.is_empty()
        || history.revision == 0
        || history.rounds.len() > usize::from(af_review_gate::rounds::MAX_REVIEW_ROUNDS)
    {
        return Err("invalid_history");
    }
    if history.legacy.is_none() && history.rounds.is_empty() {
        return Err("invalid_history");
    }

    let legacy_summary = if let Some(legacy) = &history.legacy {
        verify_envelope(policy_key, &legacy.envelope)?;
        let legacy_value: Value =
            serde_json::from_str(&legacy.envelope.payload).map_err(|_| "invalid_history")?;
        let summary = inspect_legacy_payload(&legacy_value, history.number)?;
        if legacy.consumed_rounds != summary.consumed_rounds
            || legacy.incomplete_records != summary.incomplete_records
        {
            return Err("invalid_history");
        }
        if legacy.completed_executions != Some(summary.consumed_rounds * 2) {
            return Err("invalid_history");
        }
        Some(summary)
    } else {
        None
    };

    let mut total_charged = history
        .legacy
        .as_ref()
        .and_then(|l| l.completed_executions)
        .unwrap_or(0);
    for r in &history.rounds {
        if r.reviewers.len() != 2 {
            return Err("invalid_history");
        }
        if let Some(count) = r.regressions
            && count == 0
        {
            return Err("invalid_history");
        }
        let reserved = r.legacy_reserved.unwrap_or(0);
        if reserved > MAX_EXECUTION_ATTEMPTS {
            return Err("invalid_history");
        }
        total_charged = total_charged
            .saturating_add(r.reviewers[0].attempts.len() + reserved)
            .saturating_add(r.reviewers[1].attempts.len() + reserved);
    }
    if total_charged > MAX_TOTAL_EXECUTIONS {
        return Err("execution_budget_exceeded");
    }

    let mut seen_sessions = BTreeSet::new();
    let mut prev_round_num: Option<u8> = None;
    let mut prev_round: Option<&HistoryRound> = None;
    let mut prev_terminal = false;
    let mut prev_approved = false;

    for (round_idx, r) in history.rounds.iter().enumerate() {
        if prev_terminal {
            return Err("invalid_history");
        }
        if prev_approved
            && let Some(prev) = prev_round
            && r.head == prev.head
            && r.merge_base == prev.merge_base
        {
            return Err("invalid_history");
        }
        if !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&r.round) {
            return Err("invalid_history");
        }
        if r.legacy_approved == Some(true) {
            let Some(summary) = &legacy_summary else {
                return Err("invalid_history");
            };
            if round_idx != 0 {
                return Err("invalid_history");
            }
            let Some(last_entry) = summary.last_entry.as_ref().and_then(Value::as_object) else {
                return Err("invalid_history");
            };
            let outcome = last_entry.get("outcome").and_then(Value::as_str);
            if !matches!(outcome, Some("passed" | "verification_failed")) {
                return Err("invalid_history");
            }
            let Some(legacy_approvals) = last_entry.get("approvals").and_then(Value::as_array)
            else {
                return Err("invalid_history");
            };
            if legacy_approvals.len() != 2
                || last_entry.get("round").and_then(Value::as_u64) != Some(u64::from(r.round))
                || last_entry.get("head").and_then(Value::as_str) != Some(r.head.as_str())
                || r.approvals.as_deref() != Some(legacy_approvals.as_slice())
                || !matches!(
                    r.outcome,
                    HistoryOutcome::Passed | HistoryOutcome::VerificationFailed
                )
            {
                return Err("invalid_history");
            }
            if let Some(mb) = last_entry.get("mergeBase").and_then(Value::as_str)
                && mb != r.merge_base
            {
                return Err("invalid_history");
            }
            if let Some(manifest) = last_entry.get("manifest").and_then(Value::as_str)
                && manifest != r.manifest
            {
                return Err("invalid_history");
            }
        } else if let Some(prev) = prev_round_num {
            if r.round != prev.saturating_add(1) {
                return Err("invalid_history");
            }
        } else if let Some(summary) = &legacy_summary {
            if usize::from(r.round) != summary.consumed_rounds.saturating_add(1) {
                return Err("invalid_history");
            }
        } else if r.round != 1 {
            return Err("invalid_history");
        }
        prev_round_num = Some(r.round);

        if !is_lower_hex(&r.head, 40)
            || !is_lower_hex(&r.merge_base, 40)
            || !is_lower_hex(&r.manifest, 64)
            || r.generation == 0
            || r.paths.is_empty()
            || r.started < 0
        {
            return Err("invalid_history");
        }
        if let Some(finished) = r.finished
            && finished < r.started
        {
            return Err("invalid_history");
        }
        let mut seen_paths = BTreeSet::new();
        for p in &r.paths {
            if p.is_empty() || !seen_paths.insert(p.as_str()) {
                return Err("invalid_history");
            }
        }

        if let Some(count) = r.regressions
            && count == 0
        {
            return Err("invalid_history");
        }
        let reserved = r.legacy_reserved.unwrap_or(0);
        let mut seen_slots = BTreeSet::new();
        let mut seen_providers = BTreeSet::new();
        for rv in &r.reviewers {
            if rv.slot > 1 || !seen_slots.insert(rv.slot) {
                return Err("invalid_history");
            }
            if rv.provider.is_empty() || rv.model.is_empty() {
                return Err("invalid_history");
            }
            let identity = format!("{}/{}", rv.provider, rv.model);
            if !seen_providers.insert(identity) {
                return Err("invalid_history");
            }
            if rv.attempts.len() + reserved > MAX_EXECUTION_ATTEMPTS {
                return Err("execution_budget_exceeded");
            }
            for (idx, a) in rv.attempts.iter().enumerate() {
                if a.attempt != idx + 1
                    || a.session.is_empty()
                    || !seen_sessions.insert(a.session.as_str())
                    || a.generation == 0
                    || a.generation > r.generation
                    || !is_lower_hex(&a.head, 40)
                    || !is_lower_hex(&a.merge_base, 40)
                    || !is_lower_hex(&a.manifest, 64)
                    || a.started < 0
                {
                    return Err("invalid_history");
                }
                match a.state {
                    AttemptState::Reserved => {
                        if r.outcome != HistoryOutcome::Incomplete
                            || a.finished.is_some()
                            || a.verdict.is_some()
                            || a.raw_sha256.is_some()
                            || a.findings.is_some()
                            || a.reason.is_some()
                        {
                            return Err("invalid_history");
                        }
                    }
                    AttemptState::Responded => {
                        let Some(finished) = a.finished else {
                            return Err("invalid_history");
                        };
                        let Some(verdict) = a.verdict.as_deref() else {
                            return Err("invalid_history");
                        };
                        let Some(raw_sha) = a.raw_sha256.as_deref() else {
                            return Err("invalid_history");
                        };
                        let Some(findings) = a.findings.as_ref() else {
                            return Err("invalid_history");
                        };
                        if finished < a.started
                            || !matches!(verdict, "approve" | "request_changes")
                            || !is_lower_hex(raw_sha, 64)
                            || !findings.iter().all(valid_finding)
                            || a.reason.is_some()
                        {
                            return Err("invalid_history");
                        }
                    }
                    AttemptState::Failed => {
                        let Some(finished) = a.finished else {
                            return Err("invalid_history");
                        };
                        if finished < a.started
                            || a.reason.is_none()
                            || a.verdict.is_some()
                            || a.raw_sha256.is_some()
                            || a.findings.is_some()
                        {
                            return Err("invalid_history");
                        }
                    }
                }
            }
        }

        let cur0 = current_response_for_slot(r, 0)?;
        let cur1 = current_response_for_slot(r, 1)?;
        let has_both_current = cur0.is_some() && cur1.is_some();
        let changes_in_attempts = r.reviewers.iter().any(|rv| {
            rv.attempts.iter().any(|a| {
                if a.state != AttemptState::Responded {
                    return false;
                }
                match (a.verdict.as_deref(), a.findings.as_deref()) {
                    (Some(verdict), Some(findings)) => has_effective_changes(verdict, findings),
                    _ => false,
                }
            })
        });
        if r.changes_seen == Some(false) && changes_in_attempts {
            return Err("invalid_history");
        }
        let changes_seen = r.changes_seen == Some(true) || changes_in_attempts;

        match r.outcome {
            HistoryOutcome::Passed | HistoryOutcome::VerificationFailed => {
                if r.legacy_approved != Some(true) {
                    let (Some(a0), Some(a1)) = (cur0, cur1) else {
                        return Err("incomplete_round");
                    };
                    let f0 = a0.findings.as_deref().unwrap_or(&[]);
                    let f1 = a1.findings.as_deref().unwrap_or(&[]);
                    if changes_seen
                        || a0.verdict.as_deref() != Some("approve")
                        || a1.verdict.as_deref() != Some("approve")
                        || !f0.iter().all(|f| f.severity == "minor")
                        || !f1.iter().all(|f| f.severity == "minor")
                    {
                        return Err("invalid_history");
                    }
                }
                prev_approved = true;
            }
            HistoryOutcome::ChangesRequested => {
                if !has_both_current
                    || r.round >= af_review_gate::rounds::MAX_REVIEW_ROUNDS
                    || !changes_seen
                {
                    return Err("invalid_history");
                }
            }
            HistoryOutcome::NeedsHuman => {
                if !has_both_current
                    || r.round != af_review_gate::rounds::MAX_REVIEW_ROUNDS
                    || !changes_seen
                {
                    return Err("invalid_history");
                }
                prev_terminal = true;
            }
            HistoryOutcome::InfraHumanReviewRequired => {
                let slot_exhausted = (0..2usize).any(|slot| {
                    matches!(current_response_for_slot(r, slot), Ok(None))
                        && slot_charged_count(r, slot) >= MAX_EXECUTION_ATTEMPTS
                });
                let total_exhausted = r.infra_hold.as_ref().is_some_and(|h| {
                    h.slot <= 1
                        && h.attempt <= MAX_EXECUTION_ATTEMPTS
                        && h.reason == "total_budget_exhausted"
                }) && total_charged >= MAX_TOTAL_EXECUTIONS;
                if !slot_exhausted && !total_exhausted {
                    return Err("invalid_history");
                }
                prev_terminal = true;
            }
            HistoryOutcome::Incomplete => {
                if has_both_current {
                    return Err("invalid_history");
                }
            }
        }

        if round_idx + 1 < history.rounds.len()
            && !matches!(
                r.outcome,
                HistoryOutcome::ChangesRequested
                    | HistoryOutcome::Passed
                    | HistoryOutcome::VerificationFailed
            )
        {
            return Err("invalid_history");
        }
        prev_round = Some(r);
    }

    Ok(legacy_summary)
}

fn matches_receipt_fields(
    outcome: Option<&str>,
    receipt_base: Option<&str>,
    receipts: Option<&BTreeMap<String, String>>,
    receipt_digest: Option<&str>,
    base: &str,
    task: &str,
    envelope: &Envelope,
) -> Result<bool, &'static str> {
    if outcome != Some("passed") {
        return Ok(false);
    }
    let task_key = sha256_hex(task.as_bytes());
    let expected_id = receipt_id(envelope)?;
    if let Some(map) = receipts {
        if receipt_base != Some(base) {
            return Ok(false);
        }
        if let Some(id) = map.get(&task_key) {
            return Ok(id == &expected_id);
        }
        let payload_digest = sha256_hex(envelope.payload.as_bytes());
        return Ok(map.get("legacy").map(String::as_str) == Some(payload_digest.as_str()));
    }
    let payload_digest = sha256_hex(envelope.payload.as_bytes());
    Ok(receipt_digest == Some(payload_digest.as_str()))
}

fn outcome_str(outcome: HistoryOutcome) -> &'static str {
    match outcome {
        HistoryOutcome::Passed => "passed",
        HistoryOutcome::VerificationFailed => "verification_failed",
        HistoryOutcome::ChangesRequested => "changes_requested",
        HistoryOutcome::NeedsHuman => "needs_human",
        HistoryOutcome::InfraHumanReviewRequired => "infra_human_review_required",
        HistoryOutcome::Incomplete => "incomplete",
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

fn git_merge_base_once(repo: &Path, base: &str, head: &str) -> Result<String, &'static str> {
    let mut cmd = crate::git_env::git_std_command();
    crate::publish_credential::strip_publish_credential_std_env(&mut cmd);
    let out = cmd
        .arg("--no-pager")
        .arg("-C")
        .arg(repo)
        .args(["merge-base", base, head])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| "merge_base_unavailable")?;
    if !out.status.success() {
        return Err("merge_base_unavailable");
    }
    let sha = String::from_utf8_lossy(&out.stdout)
        .trim()
        .to_ascii_lowercase();
    if !is_lower_hex(&sha, 40) {
        return Err("merge_base_unavailable");
    }
    Ok(sha)
}

fn git_commit_exists(repo: &Path, sha: &str) -> bool {
    let mut cmd = crate::git_env::git_std_command();
    crate::publish_credential::strip_publish_credential_std_env(&mut cmd);
    cmd.arg("--no-pager")
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn git_has_origin_remote(repo: &Path) -> bool {
    let mut cmd = crate::git_env::git_std_command();
    crate::publish_credential::strip_publish_credential_std_env(&mut cmd);
    cmd.arg("--no-pager")
        .arg("-C")
        .arg(repo)
        .args(["remote", "get-url", "origin"])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && !out.stdout.iter().all(u8::is_ascii_whitespace))
}

fn git_fetch_commit_from_origin(repo: &Path, sha: &str) -> bool {
    let mut cmd = crate::git_env::git_std_command();
    crate::publish_credential::strip_publish_credential_std_env(&mut cmd);
    let Ok(mut child) = cmd
        .arg("--no-pager")
        .arg("-C")
        .arg(repo)
        .args(["fetch", "--no-tags", "origin", sha])
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn resolve_git_merge_base(repo: &Path, base: &str, head: &str) -> Result<String, &'static str> {
    if !is_hex40(base) || !is_hex40(head) {
        return Err("invalid_target");
    }
    if let Ok(sha) = git_merge_base_once(repo, base, head) {
        return Ok(sha);
    }
    if !git_commit_exists(repo, base)
        && git_has_origin_remote(repo)
        && git_fetch_commit_from_origin(repo, base)
    {
        return git_merge_base_once(repo, base, head);
    }
    Err("merge_base_unavailable")
}

fn sanitize_finding_fragment(raw: &str) -> String {
    let redacted = af_redact::redact_sensitive_text_untruncated(raw);
    redacted
        .replace(['\r', '\n'], " ")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn extract_redacted_findings(round: &HistoryRound) -> Vec<String> {
    let mut out = Vec::new();
    let mut total_chars = 0usize;
    for slot in 0..round.reviewers.len() {
        let Ok(Some(attempt)) = current_response_for_slot(round, slot) else {
            continue;
        };
        let Some(findings) = attempt.findings.as_ref() else {
            continue;
        };
        for finding in findings {
            if out.len() >= MAX_FINDINGS_IN_FEEDBACK {
                return out;
            }
            let safe_path = sanitize_finding_fragment(&finding.path);
            let safe_msg = sanitize_finding_fragment(&finding.message);
            let raw = format!(
                "[{}] {}:{} - {}",
                finding.severity, safe_path, finding.line, safe_msg
            );
            let remaining = MAX_FINDINGS_TOTAL_CHARS.saturating_sub(total_chars);
            if remaining == 0 {
                return out;
            }
            let max_len = MAX_FINDING_LINE_CHARS.min(remaining);
            let bounded = truncate_chars(&raw, max_len);
            let len = bounded.chars().count();
            if len == 0 || total_chars.saturating_add(len) > MAX_FINDINGS_TOTAL_CHARS {
                return out;
            }
            total_chars += len;
            out.push(bounded);
        }
    }
    out
}

fn extract_lesson_findings(round: &HistoryRound) -> Vec<LessonFinding> {
    let mut out = Vec::new();
    for slot in 0..round.reviewers.len() {
        let Ok(Some(attempt)) = current_response_for_slot(round, slot) else {
            continue;
        };
        let Some(findings) = attempt.findings.as_ref() else {
            continue;
        };
        for finding in findings {
            let safe_msg = sanitize_finding_fragment(&finding.message);
            if safe_msg.trim().is_empty() {
                continue;
            }
            out.push(LessonFinding {
                severity: finding.severity.clone(),
                message: safe_msg,
            });
        }
    }
    out
}

struct V2VerifyArgs<'a> {
    policy: &'a Policy,
    project: &'a str,
    branch: &'a str,
    history_value: Value,
    history_digest: &'a str,
    checkpoint_opt: &'a Option<(PathBuf, Vec<u8>)>,
    floor_opt: &'a Option<(PathBuf, Vec<u8>)>,
}

impl Observation {
    pub fn check(&self, dir: &Path, repo: &Path, target: &Target) -> Result<(), &'static str> {
        self.check_with_hook(dir, repo, target, || {})
    }

    pub fn check_rejection(
        &self,
        dir: &Path,
        repo: &Path,
        project: &str,
        head: &str,
    ) -> Result<Option<ReviewRejectionSummary>, &'static str> {
        let dir = private_directory(dir, repo)?;
        let policy_path = dir.join("policy.json");
        let policy_raw = read_bounded(
            &policy_path,
            MAX_POLICY_BYTES,
            "missing_policy",
            "invalid_policy",
            "invalid_policy",
            "invalid_policy",
        )?;
        let policy: Policy = serde_json::from_slice(&policy_raw).map_err(|_| "invalid_policy")?;
        if policy.repo != self.repo {
            return Err("invalid_policy");
        }
        let history_dir_input = self
            .history_dir
            .as_deref()
            .ok_or("missing_history_directory")?;
        let history_dir = private_directory(history_dir_input, repo)?;
        let pr_file = format!("pr-{}.json", self.pr);
        let history_path = history_dir.join(&pr_file);
        let history_raw = read_bounded(
            &history_path,
            MAX_HISTORY_BYTES,
            "missing_history",
            "invalid_history",
            "unreadable_history",
            "oversized_history",
        )?;
        let history_envelope: Envelope =
            serde_json::from_slice(&history_raw).map_err(|_| "invalid_history")?;
        verify_envelope(&policy.key, &history_envelope)?;
        let history_digest = envelope_digest(&history_envelope)?;
        let history_value: Value =
            serde_json::from_str(&history_envelope.payload).map_err(|_| "invalid_history")?;
        if history_value.get("schema").and_then(Value::as_str) != Some(HISTORY_SCHEMA) {
            return Ok(None);
        }
        let (branch, base) = self.base.as_ref().ok_or("missing_pr_base")?;
        if policy.branch != *branch {
            return Err("invalid_policy");
        }
        let checkpoints_dir = dir.join("checkpoints");
        let checkpoint_opt = read_optional_in_private_dir(
            &checkpoints_dir,
            repo,
            &pr_file,
            MAX_CHECKPOINT_BYTES,
            "invalid_checkpoint",
        )?;
        let floors_dir = history_dir.join("floors");
        let floor_opt = read_optional_in_private_dir(
            &floors_dir,
            repo,
            &pr_file,
            MAX_FLOOR_BYTES,
            "invalid_floor",
        )?;
        let (history, _) = self.verify_v2_envelope(V2VerifyArgs {
            policy: &policy,
            project,
            branch,
            history_value,
            history_digest: &history_digest,
            checkpoint_opt: &checkpoint_opt,
            floor_opt: &floor_opt,
        })?;
        let Some(last) = history.rounds.last() else {
            return Ok(None);
        };
        let reason = match last.outcome {
            HistoryOutcome::ChangesRequested => "changes_requested",
            HistoryOutcome::NeedsHuman => "human_review_required",
            _ => return Ok(None),
        };
        if last.head != head {
            return Err("stale_review_rejection");
        }
        let actual_merge_base = resolve_git_merge_base(repo, base, head)?;
        if last.merge_base != actual_merge_base {
            return Err("stale_review_rejection");
        }
        let findings = extract_redacted_findings(last);
        let lesson_findings = extract_lesson_findings(last);
        if read_bounded(
            &policy_path,
            MAX_POLICY_BYTES,
            "missing_policy",
            "invalid_policy",
            "invalid_policy",
            "invalid_policy",
        )? != policy_raw
            || read_bounded(
                &history_path,
                MAX_HISTORY_BYTES,
                "missing_history",
                "invalid_history",
                "unreadable_history",
                "oversized_history",
            )? != history_raw
        {
            return Err("proof_changed");
        }
        let cp_after = read_optional_in_private_dir(
            &checkpoints_dir,
            repo,
            &pr_file,
            MAX_CHECKPOINT_BYTES,
            "invalid_checkpoint",
        )?;
        if cp_after != checkpoint_opt {
            return Err("proof_changed");
        }
        let fl_after = read_optional_in_private_dir(
            &floors_dir,
            repo,
            &pr_file,
            MAX_FLOOR_BYTES,
            "invalid_floor",
        )?;
        if fl_after != floor_opt {
            return Err("proof_changed");
        }
        Ok(Some(ReviewRejectionSummary {
            round: last.round,
            outcome: reason,
            head_sha: last.head.clone(),
            base_sha: last.merge_base.clone(),
            manifest_sha256: last.manifest.clone(),
            findings,
            lesson_findings,
        }))
    }

    fn verify_v2_envelope(
        &self,
        args: V2VerifyArgs<'_>,
    ) -> Result<(ReviewHistory, Option<LegacySummary>), &'static str> {
        let Some((_, ref cp_raw)) = *args.checkpoint_opt else {
            return Err("missing_checkpoint");
        };
        let cp_envelope: Envelope =
            serde_json::from_slice(cp_raw).map_err(|_| "invalid_checkpoint")?;
        verify_envelope(&args.policy.key, &cp_envelope)?;
        let checkpoint: HistoryCheckpoint =
            serde_json::from_str(&cp_envelope.payload).map_err(|_| "invalid_checkpoint")?;
        if checkpoint.schema != CHECKPOINT_SCHEMA
            || checkpoint.project != args.project
            || checkpoint.repo != self.repo
            || checkpoint.branch != args.branch
            || checkpoint.number != self.pr
            || checkpoint.revision == 0
            || !is_lower_hex(&checkpoint.history_sha256, 64)
        {
            return Err("invalid_checkpoint");
        }
        let floor = if let Some((_, ref fl_raw)) = *args.floor_opt {
            let fl_envelope: Envelope =
                serde_json::from_slice(fl_raw).map_err(|_| "invalid_floor")?;
            verify_envelope(&args.policy.key, &fl_envelope)?;
            let parsed: HistoryFloor =
                serde_json::from_str(&fl_envelope.payload).map_err(|_| "invalid_floor")?;
            if parsed.schema != FLOOR_SCHEMA
                || parsed.number != self.pr
                || parsed.revision == 0
                || !is_lower_hex(&parsed.history_sha256, 64)
            {
                return Err("invalid_floor");
            }
            Some(parsed)
        } else {
            None
        };
        let history: ReviewHistory =
            serde_json::from_value(args.history_value).map_err(|_| "invalid_history")?;
        let legacy_summary = validate_history(
            &history,
            self.pr,
            args.project,
            &self.repo,
            args.branch,
            &args.policy.key,
        )?;
        if let Some(ref fl) = floor {
            if checkpoint.revision < fl.revision
                || (checkpoint.revision == fl.revision
                    && checkpoint.history_sha256 != fl.history_sha256)
            {
                return Err("history_rollback");
            }
            if history.revision < fl.revision
                || (history.revision == fl.revision && args.history_digest != fl.history_sha256)
            {
                return Err("history_rollback");
            }
        }
        if history.revision != checkpoint.revision
            || args.history_digest != checkpoint.history_sha256
        {
            return Err("history_rollback");
        }
        Ok((history, legacy_summary))
    }

    fn check_with_hook(
        &self,
        dir: &Path,
        repo: &Path,
        target: &Target,
        after_validate: impl FnOnce(),
    ) -> Result<(), &'static str> {
        let dir = private_directory(dir, repo)?;
        let policy_path = dir.join("policy.json");
        let policy_raw = read_bounded(
            &policy_path,
            MAX_POLICY_BYTES,
            "missing_policy",
            "invalid_policy",
            "invalid_policy",
            "invalid_policy",
        )?;
        let policy: Policy = serde_json::from_slice(&policy_raw).map_err(|_| "invalid_policy")?;
        let proof_path = target.path(&dir);
        let proof_raw = read_proof(&proof_path)?;
        let proof_envelope: Envelope =
            serde_json::from_slice(&proof_raw).map_err(|_| "invalid_envelope")?;
        let (proof, binding) = self.validate_proof(&policy, target, &proof_envelope)?;

        let history_dir_input = self
            .history_dir
            .as_deref()
            .ok_or("missing_history_directory")?;
        let history_dir = private_directory(history_dir_input, repo)?;
        let pr_file = format!("pr-{}.json", self.pr);
        let history_path = history_dir.join(&pr_file);
        let history_raw = read_bounded(
            &history_path,
            MAX_HISTORY_BYTES,
            "missing_history",
            "invalid_history",
            "unreadable_history",
            "oversized_history",
        )?;
        let history_envelope: Envelope =
            serde_json::from_slice(&history_raw).map_err(|_| "invalid_history")?;
        verify_envelope(&policy.key, &history_envelope)?;
        let history_digest = envelope_digest(&history_envelope)?;

        let checkpoints_dir = dir.join("checkpoints");
        let checkpoint_opt = read_optional_in_private_dir(
            &checkpoints_dir,
            repo,
            &pr_file,
            MAX_CHECKPOINT_BYTES,
            "invalid_checkpoint",
        )?;
        let floors_dir = history_dir.join("floors");
        let floor_opt = read_optional_in_private_dir(
            &floors_dir,
            repo,
            &pr_file,
            MAX_FLOOR_BYTES,
            "invalid_floor",
        )?;

        let history_value: Value =
            serde_json::from_str(&history_envelope.payload).map_err(|_| "invalid_history")?;
        let (branch, base) = self.base.as_ref().ok_or("missing_pr_base")?;

        if history_value.get("schema").and_then(Value::as_str) == Some(HISTORY_SCHEMA) {
            let (history, legacy_summary) = self.verify_v2_envelope(V2VerifyArgs {
                policy: &policy,
                project: &binding.target.project,
                branch,
                history_value,
                history_digest: &history_digest,
                checkpoint_opt: &checkpoint_opt,
                floor_opt: &floor_opt,
            })?;

            if let Some(last) = history.rounds.last() {
                match last.outcome {
                    HistoryOutcome::Passed => {}
                    HistoryOutcome::Incomplete => return Err("incomplete_round"),
                    HistoryOutcome::InfraHumanReviewRequired => {
                        return Err("infra_human_review_required");
                    }
                    HistoryOutcome::NeedsHuman => return Err("human_review_required"),
                    HistoryOutcome::ChangesRequested => return Err("changes_requested"),
                    HistoryOutcome::VerificationFailed => return Err("verification_failed"),
                }
                if last.round != proof.round
                    || last.head != binding.target.head
                    || last.manifest != binding.reviews.manifest
                {
                    return Err("stale_history_authorization");
                }
                let matched = matches_receipt_fields(
                    Some(outcome_str(last.outcome)),
                    last.receipt_base.as_deref(),
                    last.receipts.as_ref(),
                    last.receipt_digest.as_deref(),
                    base,
                    &binding.target.run,
                    &proof_envelope,
                )?;
                if !matched {
                    return Err("revoked_or_mismatched_receipt");
                }
            } else {
                let legacy_last = legacy_summary
                    .and_then(|s| s.last_entry)
                    .ok_or("invalid_history")?;
                Self::validate_legacy_entry(&legacy_last, &proof, &binding, base, &proof_envelope)?;
            }
        } else {
            if checkpoint_opt.is_some() || floor_opt.is_some() {
                return Err("history_rollback");
            }
            let summary = inspect_legacy_payload(&history_value, self.pr)?;
            let legacy_last = summary.last_entry.ok_or("invalid_history")?;
            Self::validate_legacy_entry(&legacy_last, &proof, &binding, base, &proof_envelope)?;
        }

        after_validate();

        if read_bounded(
            &policy_path,
            MAX_POLICY_BYTES,
            "missing_policy",
            "invalid_policy",
            "invalid_policy",
            "invalid_policy",
        )? != policy_raw
            || read_proof(&proof_path)? != proof_raw
            || read_bounded(
                &history_path,
                MAX_HISTORY_BYTES,
                "missing_history",
                "invalid_history",
                "unreadable_history",
                "oversized_history",
            )? != history_raw
        {
            return Err("proof_changed");
        }
        let cp_after = read_optional_in_private_dir(
            &checkpoints_dir,
            repo,
            &pr_file,
            MAX_CHECKPOINT_BYTES,
            "invalid_checkpoint",
        )?;
        if cp_after != checkpoint_opt {
            return Err("proof_changed");
        }
        let fl_after = read_optional_in_private_dir(
            &floors_dir,
            repo,
            &pr_file,
            MAX_FLOOR_BYTES,
            "invalid_floor",
        )?;
        if fl_after != floor_opt {
            return Err("proof_changed");
        }

        Ok(())
    }

    fn validate_legacy_entry(
        entry: &Value,
        proof: &Proof,
        binding: &ReceiptBinding,
        base: &str,
        proof_envelope: &Envelope,
    ) -> Result<(), &'static str> {
        let map = entry.as_object().ok_or("invalid_history")?;
        let outcome = map.get("outcome").and_then(Value::as_str);
        match outcome {
            Some("passed") => {}
            Some("needs_human") => return Err("human_review_required"),
            Some("infra_human_review_required") => return Err("infra_human_review_required"),
            Some("incomplete") => return Err("incomplete_round"),
            _ => return Err("stale_history_authorization"),
        }
        if map.get("round").and_then(Value::as_u64) != Some(u64::from(proof.round))
            || map.get("head").and_then(Value::as_str) != Some(binding.target.head.as_str())
        {
            return Err("stale_history_authorization");
        }
        if let Some(manifest) = map.get("manifest").and_then(Value::as_str)
            && manifest != binding.reviews.manifest
        {
            return Err("stale_history_authorization");
        }
        if let Some(mb) = map.get("mergeBase").and_then(Value::as_str)
            && !is_hex40(mb)
        {
            return Err("invalid_history");
        }
        if let Some(approvals) = map.get("approvals").and_then(Value::as_array)
            && approvals.len() != 2
        {
            return Err("invalid_history");
        }
        let receipts_map: Option<BTreeMap<String, String>> = match map.get("receipts") {
            Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| "invalid_history")?),
            None => None,
        };
        let matched = matches_receipt_fields(
            outcome,
            map.get("receiptBase").and_then(Value::as_str),
            receipts_map.as_ref(),
            map.get("receiptDigest").and_then(Value::as_str),
            base,
            &binding.target.run,
            proof_envelope,
        )?;
        if !matched {
            return Err("revoked_or_mismatched_receipt");
        }
        Ok(())
    }

    #[cfg(test)]
    fn validate(
        &self,
        policy: &Policy,
        target: &Target,
        envelope: &Envelope,
    ) -> Result<(), &'static str> {
        self.validate_proof(policy, target, envelope).map(|_| ())
    }

    fn validate_proof(
        &self,
        policy: &Policy,
        target: &Target,
        envelope: &Envelope,
    ) -> Result<(Proof, ReceiptBinding), &'static str> {
        verify_envelope(&policy.key, envelope)?;
        let proof: Proof =
            serde_json::from_str(&envelope.payload).map_err(|_| "invalid_payload")?;
        let (branch, base) = self.base.as_ref().ok_or("missing_pr_base")?;
        if self.repo.is_empty()
            || self.repo != policy.repo
            || proof.repo != self.repo
            || proof.pr != self.pr
            || branch != &policy.branch
            || proof.branch != *branch
            || !is_hex40(base)
            || proof.base != *base
        {
            return Err("wrong_pr_base");
        }
        if !(0..=MAX_PROOF_AGE_SECS).contains(&self.now.saturating_sub(proof.issued))
            || !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&proof.round)
            || proof.receipt.len() > MAX_RECEIPT_BYTES
            || !target.accepts(proof.receipt.as_bytes())
        {
            return Err("expired_or_invalid_proof");
        }
        let binding: ReceiptBinding =
            serde_json::from_str(&proof.receipt).map_err(|_| "expired_or_invalid_proof")?;
        if binding.schema != RECEIPT_SCHEMA
            || binding.regressions == 0
            || binding.reviews.head != binding.target.head
            || binding.reviews.submissions[0] == binding.reviews.submissions[1]
            || !binding
                .reviews
                .submissions
                .iter()
                .all(|s| is_lower_hex(s, 64))
            || !is_lower_hex(&binding.reviews.manifest, 64)
            || !is_lower_hex(&binding.report, 64)
            || !is_lower_hex(&binding.checksum, 64)
        {
            return Err("expired_or_invalid_proof");
        }
        Ok((proof, binding))
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub(in crate::factory) struct TestSigner {
        pub(in crate::factory) public_key_b64: String,
        private_pem: String,
    }

    impl TestSigner {
        pub(in crate::factory) fn generate() -> Self {
            let output = Command::new("node")
                .arg("-e")
                .arg(
                    "const c=require('node:crypto');const p=c.generateKeyPairSync('ec',{namedCurve:'prime256v1'});process.stdout.write(JSON.stringify({pub:p.publicKey.export({type:'spki',format:'der'}).toString('base64'),priv:p.privateKey.export({type:'pkcs8',format:'pem'})}));",
                )
                .output()
                .expect("node signer");
            assert!(output.status.success());
            let parsed: Value = serde_json::from_slice(&output.stdout).expect("signer json");
            Self {
                public_key_b64: parsed["pub"].as_str().unwrap().to_string(),
                private_pem: parsed["priv"].as_str().unwrap().to_string(),
            }
        }

        pub(in crate::factory) fn seal_raw(&self, payload: &str) -> (String, String) {
            let req = json!({"priv": self.private_pem, "payload": payload}).to_string();
            let mut child = Command::new("node")
                .arg("-e")
                .arg(
                    "const fs=require('node:fs'),c=require('node:crypto');const i=JSON.parse(fs.readFileSync(0,'utf8'));const sig=c.sign('sha256',Buffer.from(i.payload),i.priv).toString('base64');process.stdout.write(JSON.stringify({payload:i.payload,signature:sig}));",
                )
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("node sign");
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(req.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success());
            let env_val: Value = serde_json::from_slice(&out.stdout).unwrap();
            let envelope_json = serde_json::to_string(&json!({
                "payload": env_val["payload"].as_str().unwrap(),
                "signature": env_val["signature"].as_str().unwrap(),
            }))
            .unwrap();
            let receipt_id = sha256_hex(
                serde_json::to_vec(&[
                    env_val["payload"].as_str().unwrap(),
                    env_val["signature"].as_str().unwrap(),
                ])
                .unwrap()
                .as_slice(),
            );
            (envelope_json, receipt_id)
        }

        pub(in crate::factory) fn seal_json(&self, value: &Value) -> (String, String, String) {
            let payload = serde_json::to_string(value).unwrap();
            let (envelope_json, rid) = self.seal_raw(&payload);
            let env_sha = sha256_hex(envelope_json.as_bytes());
            (envelope_json, rid, env_sha)
        }
    }

    pub(in crate::factory) fn make_private_dir(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    pub(in crate::factory) fn make_receipt(
        project: &str,
        run: &str,
        head: &str,
        manifest: &str,
    ) -> String {
        #[derive(Serialize)]
        struct TestTarget<'a> {
            project: &'a str,
            run: &'a str,
            head: &'a str,
        }
        #[derive(Serialize)]
        struct TestReviews<'a> {
            head: &'a str,
            manifest: &'a str,
            submissions: [String; 2],
        }
        let target = TestTarget { project, run, head };
        let reviews = TestReviews {
            head,
            manifest,
            submissions: ["c".repeat(64), "d".repeat(64)],
        };
        let report = "e".repeat(64);
        let checksum_input =
            serde_json::to_vec(&(RECEIPT_SCHEMA, &target, 1usize, &reviews, &report)).unwrap();
        let checksum = sha256_hex(&checksum_input);
        serde_json::to_string(&json!({
            "schema": RECEIPT_SCHEMA,
            "target": target,
            "regressions": 1,
            "reviews": reviews,
            "report": report,
            "checksum": checksum,
        }))
        .unwrap()
    }

    pub(in crate::factory) fn make_v2_round(
        round: u8,
        head: &str,
        merge_base: &str,
        manifest: &str,
        outcome: &str,
        (receipt_base, receipts): (Option<&str>, Option<Value>),
        [attempts_a, attempts_b]: [Vec<Value>; 2],
    ) -> Value {
        let mut obj = json!({
            "round": round,
            "head": head,
            "mergeBase": merge_base,
            "manifest": manifest,
            "generation": 1,
            "paths": ["src/lib.rs"],
            "started": 1000,
            "finished": 1010,
            "outcome": outcome,
            "reviewers": [
                {"slot": 0, "provider": "agy", "model": "model-a", "attempts": attempts_a},
                {"slot": 1, "provider": "claude", "model": "model-b", "attempts": attempts_b},
            ]
        });
        if let Some(base) = receipt_base {
            obj["receiptBase"] = json!(base);
        }
        if let Some(map) = receipts {
            obj["receipts"] = map;
        }
        obj
    }

    pub(in crate::factory) fn ok_attempt(
        attempt: usize,
        session: &str,
        head: &str,
        merge_base: &str,
        manifest: &str,
        verdict: &str,
    ) -> Value {
        json!({
            "attempt": attempt,
            "session": session,
            "generation": 1,
            "head": head,
            "mergeBase": merge_base,
            "manifest": manifest,
            "started": 1000,
            "finished": 1005,
            "state": "responded",
            "verdict": verdict,
            "raw_sha256": "1".repeat(64),
            "findings": [],
        })
    }

    pub(in crate::factory) fn failed_attempt(
        attempt: usize,
        session: &str,
        head: &str,
        merge_base: &str,
        manifest: &str,
        reason: &str,
    ) -> Value {
        json!({
            "attempt": attempt,
            "session": session,
            "generation": 1,
            "head": head,
            "mergeBase": merge_base,
            "manifest": manifest,
            "started": 1000,
            "finished": 1005,
            "state": "failed",
            "reason": reason,
        })
    }

    pub(in crate::factory) struct ProofSpec<'a> {
        pub(in crate::factory) repo: &'a str,
        pub(in crate::factory) branch: &'a str,
        pub(in crate::factory) pr: u64,
        pub(in crate::factory) base: &'a str,
        pub(in crate::factory) project: &'a str,
        pub(in crate::factory) run: &'a str,
        pub(in crate::factory) head: &'a str,
        pub(in crate::factory) issued: i64,
        pub(in crate::factory) round: u8,
        pub(in crate::factory) manifest: &'a str,
    }

    pub(in crate::factory) fn write_policy_and_proof(
        signer: &TestSigner,
        evidence_dir: &Path,
        history_dir: &Path,
        spec: ProofSpec<'_>,
    ) -> (String, String, String) {
        make_private_dir(evidence_dir);
        make_private_dir(history_dir);
        let policy =
            json!({"repo": spec.repo, "branch": spec.branch, "key": signer.public_key_b64});
        std::fs::write(
            evidence_dir.join("policy.json"),
            serde_json::to_vec(&policy).unwrap(),
        )
        .unwrap();
        let target = Target::new(spec.project, spec.run, spec.head).unwrap();
        let receipt = make_receipt(spec.project, spec.run, spec.head, spec.manifest);
        let proof_payload = json!({
            "repo": spec.repo,
            "pr": spec.pr,
            "branch": spec.branch,
            "base": spec.base,
            "issued": spec.issued,
            "round": spec.round,
            "receipt": receipt,
        });
        let (proof_env, rid, _) = signer.seal_json(&proof_payload);
        let payload_sha = sha256_hex(serde_json::to_string(&proof_payload).unwrap().as_bytes());
        std::fs::write(target.path(evidence_dir), &proof_env).unwrap();
        (proof_env, rid, payload_sha)
    }

    pub(in crate::factory) fn write_v2_history_and_checkpoint(
        signer: &TestSigner,
        (evidence_dir, history_dir): (&Path, &Path),
        project: &str,
        repo: &str,
        pr: u64,
        revision: u64,
        rounds: Vec<Value>,
    ) -> String {
        let branch = "main";
        let history = json!({
            "schema": HISTORY_SCHEMA,
            "number": pr,
            "project": project,
            "repo": repo,
            "branch": branch,
            "revision": revision,
            "rounds": rounds,
        });
        let (hist_env, _, hist_sha) = signer.seal_json(&history);
        let pr_file = format!("pr-{pr}.json");
        std::fs::write(history_dir.join(&pr_file), &hist_env).unwrap();
        let cp_dir = evidence_dir.join("checkpoints");
        make_private_dir(&cp_dir);
        let cp = json!({
            "schema": CHECKPOINT_SCHEMA,
            "project": project,
            "repo": repo,
            "branch": branch,
            "number": pr,
            "revision": revision,
            "history_sha256": hist_sha,
        });
        let (cp_env, _, _) = signer.seal_json(&cp);
        std::fs::write(cp_dir.join(&pr_file), cp_env).unwrap();
        let fl_dir = history_dir.join("floors");
        make_private_dir(&fl_dir);
        let fl = json!({
            "schema": FLOOR_SCHEMA,
            "number": pr,
            "revision": revision,
            "history_sha256": hist_sha,
        });
        let (fl_env, _, _) = signer.seal_json(&fl);
        std::fs::write(fl_dir.join(&pr_file), fl_env).unwrap();
        hist_sha
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use serde_json::json;

    struct TempEnv {
        root: PathBuf,
        repo: PathBuf,
        evidence: PathBuf,
        history: PathBuf,
    }

    impl TempEnv {
        pub fn new(label: &str) -> Self {
            let unique = format!(
                "af-sr-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let root = std::env::temp_dir().join(unique);
            let repo = root.join("repo");
            let evidence = root.join("evidence");
            let history = root.join("history");
            std::fs::create_dir_all(&repo).unwrap();
            make_private_dir(&evidence);
            make_private_dir(&history);
            Self {
                root,
                repo,
                evidence,
                history,
            }
        }
    }

    impl Drop for TempEnv {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn base_obs(env: &TempEnv, pr: u64, base: &str, now: i64) -> Observation {
        Observation {
            repo: "org/repo".into(),
            pr,
            base: Some(("main".into(), base.into())),
            now,
            history_dir: Some(env.history.clone()),
        }
    }

    #[test]
    fn signed_receipt_requires_matching_run_base_pr_and_time() {
        let policy = Policy {
            repo: "org/repo".into(),
            branch: "main".into(),
            key: "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAETiR6BC/aAHzPTQ+uftUUimkOplrphE7XLYy47sadQpxT/Kl5HtZVdhtYiqI59Vpi6j20YJxaxepKluvSs35pfg==".into(),
        };
        let mut envelope = Envelope {
            payload: r##"{"repo":"org/repo","pr":32,"branch":"main","base":"ffffffffffffffffffffffffffffffffffffffff","issued":1234,"round":1,"receipt":"{\"schema\":\"af-local-readiness/1\",\"target\":{\"project\":\"p\",\"run\":\"r\",\"head\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"},\"regressions\":1,\"reviews\":{\"head\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"manifest\":\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\",\"submissions\":[\"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc\",\"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd\"]},\"report\":\"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee\",\"checksum\":\"f5eac05865bcc76ae6bff2e61e0b9232a1cbb79027245150e0977400f3a34c44\"}"}"##.into(),
            signature: "MEYCIQCJJqiG/Vg4/3djl+vnpQqtNyGq5i3LI8enNWkgg+pEtwIhAPWLTCj3NmnT4CAfkpyzhsMaPpDyib4WIZLYdr7fN2jh".into(),
        };
        let head = "a".repeat(40);
        let target = Target::new("p", "r", &head).unwrap();
        let mut obs = Observation {
            repo: policy.repo.clone(),
            pr: 32,
            base: Some(("main".into(), "f".repeat(40))),
            now: 1235,
            history_dir: None,
        };
        obs.validate(&policy, &target, &envelope).unwrap();
        assert!(
            obs.validate(
                &policy,
                &Target::new("p", "other", &head).unwrap(),
                &envelope
            )
            .is_err()
        );
        obs.now = 90000;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.now = 1235;
        obs.pr = 33;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.pr = 32;
        obs.base = Some(("main".into(), "b".repeat(40)));
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        obs.base = None;
        assert!(obs.validate(&policy, &target, &envelope).is_err());
        envelope.payload.push(' ');
        assert_eq!(
            obs.validate(&policy, &target, &envelope),
            Err("invalid_signature")
        );
    }

    #[test]
    fn signed_readiness_accepts_current_completed_round() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("accept");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![
                    failed_attempt(1, "s2", &head, &base, &manifest, "timeout"),
                    ok_attempt(2, "s3", &head, &base, &manifest, "approve"),
                ],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            4,
            vec![round],
        );
        base_obs(&env, 32, &base, 1200)
            .check(&env.evidence, &env.repo, &target)
            .unwrap();
    }

    #[test]
    fn signed_readiness_rejects_tampered_history() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("tampered");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        let path = env.history.join("pr-32.json");
        let mut hist: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut payload = hist["payload"].as_str().unwrap().to_string();
        payload.push(' ');
        hist["payload"] = json!(payload);
        std::fs::write(&path, serde_json::to_vec(&hist).unwrap()).unwrap();
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_signature")
        );
    }

    #[test]
    fn signed_readiness_rejects_corrupt_attempt_sequence() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("corrupt-seq");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![
                    failed_attempt(1, "s1", &head, &base, &manifest, "timeout"),
                    failed_attempt(2, "s2", &head, &base, &manifest, "timeout"),
                    ok_attempt(3, "s3", &head, &base, &manifest, "approve"),
                ],
                vec![ok_attempt(1, "s4", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            3,
            vec![round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("execution_budget_exceeded")
        );

        let dup_session_round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "dup", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "dup", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            4,
            vec![dup_session_round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );

        let skipped_attempt_round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(2, "s10", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s11", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            5,
            vec![skipped_attempt_round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );
    }

    #[test]
    fn signed_readiness_rejects_incomplete_round() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("incomplete");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "incomplete",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![failed_attempt(1, "s2", &head, &base, &manifest, "timeout")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("incomplete_round")
        );
    }

    #[test]
    fn signed_readiness_rejects_infra_exhaustion() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("infra");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let mut round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "infra_human_review_required",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![
                    failed_attempt(1, "s2", &head, &base, &manifest, "timeout"),
                    failed_attempt(2, "s3", &head, &base, &manifest, "nonzero_exit"),
                ],
            ],
        );
        round["infraHold"] = json!({"slot": 1, "attempt": 2, "reason": "nonzero_exit"});
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            3,
            vec![round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("infra_human_review_required")
        );
    }

    #[test]
    fn signed_readiness_rejects_convergence_hold() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("convergence");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let m1 = "1".repeat(64);
        let m2 = "2".repeat(64);
        let m3 = "3".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 3,
                manifest: &m3,
            },
        );
        let r1 = make_v2_round(
            1,
            &head,
            &base,
            &m1,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &head, &base, &m1, "request_changes")],
                vec![ok_attempt(1, "s2", &head, &base, &m1, "approve")],
            ],
        );
        let r2 = make_v2_round(
            2,
            &head,
            &base,
            &m2,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s3", &head, &base, &m2, "request_changes")],
                vec![ok_attempt(1, "s4", &head, &base, &m2, "approve")],
            ],
        );
        let r3 = make_v2_round(
            3,
            &head,
            &base,
            &m3,
            "needs_human",
            (None, None),
            [
                vec![ok_attempt(1, "s5", &head, &base, &m3, "request_changes")],
                vec![ok_attempt(1, "s6", &head, &base, &m3, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            6,
            vec![r1, r2, r3],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("human_review_required")
        );
    }

    #[test]
    fn signed_readiness_rejects_previous_round_receipt() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("prev-round");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let m1 = "1".repeat(64);
        let m2 = "2".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &m1,
            },
        );
        let r1 = make_v2_round(
            1,
            &head,
            &base,
            &m1,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &head, &base, &m1, "request_changes")],
                vec![ok_attempt(1, "s2", &head, &base, &m1, "approve")],
            ],
        );
        let r2 = make_v2_round(
            2,
            &head,
            &base,
            &m2,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s3", &head, &base, &m2, "approve")],
                vec![ok_attempt(1, "s4", &head, &base, &m2, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            4,
            vec![r1, r2],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("stale_history_authorization")
        );
    }

    #[test]
    fn signed_readiness_rejects_replayed_history_revision() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("replay");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let r1 = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![r1.clone()],
        );
        let old_hist = std::fs::read(env.history.join("pr-32.json")).unwrap();
        let r2 = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "verification_failed",
            (None, None),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            3,
            vec![r2],
        );
        std::fs::write(env.history.join("pr-32.json"), old_hist).unwrap();
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("history_rollback")
        );
    }

    #[test]
    fn signed_readiness_rejects_stale_partial_approval() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("stale-partial");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let old_manifest = "1".repeat(64);
        let new_manifest = "2".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &new_manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &new_manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &old_manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &new_manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("incomplete_round")
        );
    }

    #[test]
    fn signed_readiness_rejects_revoked_task_receipt() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("revoked-task");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (
                Some(&base),
                Some(json!({ sha256_hex(b"r1"): "9".repeat(64) })),
            ),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("revoked_or_mismatched_receipt")
        );
    }

    #[test]
    fn signed_readiness_retains_independent_task_receipts() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("two-tasks");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let t1 = Target::new("p", "r1", &head).unwrap();
        let t2 = Target::new("p", "r2", &head).unwrap();
        let (_, rid1, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let (_, rid2, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r2",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (
                Some(&base),
                Some(json!({ sha256_hex(b"r1"): rid1, sha256_hex(b"r2"): rid2 })),
            ),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        let obs = base_obs(&env, 32, &base, 1200);
        obs.check(&env.evidence, &env.repo, &t1).unwrap();
        obs.check(&env.evidence, &env.repo, &t2).unwrap();
    }

    #[test]
    fn signed_readiness_enforces_exact_age_boundaries() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("age");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        assert!(
            base_obs(&env, 32, &base, 1000)
                .check(&env.evidence, &env.repo, &target)
                .is_ok()
        );
        assert!(
            base_obs(&env, 32, &base, 87_400)
                .check(&env.evidence, &env.repo, &target)
                .is_ok()
        );
        assert_eq!(
            base_obs(&env, 32, &base, 999).check(&env.evidence, &env.repo, &target),
            Err("expired_or_invalid_proof")
        );
        assert_eq!(
            base_obs(&env, 32, &base, 87_401).check(&env.evidence, &env.repo, &target),
            Err("expired_or_invalid_proof")
        );
    }

    #[test]
    fn signed_readiness_rejects_changed_files_during_validation() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("toctou");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        let obs = base_obs(&env, 32, &base, 1200);
        for rel in [
            "checkpoints/pr-32.json",
            "policy.json",
            "../history/pr-32.json",
            "../history/floors/pr-32.json",
        ] {
            let path = env.evidence.join(rel);
            let orig = std::fs::read(&path).unwrap();
            let err = obs
                .check_with_hook(&env.evidence, &env.repo, &target, || {
                    let mut mutated = orig.clone();
                    mutated.push(b'\n');
                    std::fs::write(&path, mutated).unwrap();
                })
                .unwrap_err();
            assert_eq!(err, "proof_changed", "{rel}");
            std::fs::write(&path, orig).unwrap();
        }
        let proof_path = target.path(&env.evidence);
        let orig_proof = std::fs::read(&proof_path).unwrap();
        let err = obs
            .check_with_hook(&env.evidence, &env.repo, &target, || {
                let mut mutated = orig_proof.clone();
                mutated.push(b'\n');
                std::fs::write(&proof_path, mutated).unwrap();
            })
            .unwrap_err();
        assert_eq!(err, "proof_changed");
        std::fs::write(&proof_path, orig_proof).unwrap();
    }

    #[test]
    fn signed_readiness_accepts_authorized_legacy_receipt() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("legacy");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, _, payload_sha) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let legacy = json!({
            "number": 32,
            "attempts": [{
                "round": 1,
                "head": head,
                "mergeBase": base,
                "manifest": manifest,
                "reviewed": true,
                "outcome": "passed",
                "receiptDigest": payload_sha,
            }]
        });
        let (hist_env, _, _) = signer.seal_json(&legacy);
        std::fs::write(env.history.join("pr-32.json"), hist_env).unwrap();
        base_obs(&env, 32, &base, 1200)
            .check(&env.evidence, &env.repo, &target)
            .unwrap();
    }

    #[test]
    fn signed_readiness_never_falls_back_after_signed_failure() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("no-fallback");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let obs = base_obs(&env, 32, &base, 1200);
        assert_eq!(
            obs.check(&env.evidence, &env.repo, &target),
            Err("missing_history")
        );
    }

    #[test]
    fn signed_readiness_preserves_legacy_receipt_map_entry_and_blocks_reissue_replay() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("legacy-map-fallback");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let t1 = Target::new("p", "r1", &head).unwrap();
        let t2 = Target::new("p", "r2", &head).unwrap();
        let (_, _, payload_sha_r1) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let (_, rid2, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r2",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let survived = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (
                Some(&base),
                Some(json!({ "legacy": payload_sha_r1, sha256_hex(b"r2"): rid2 })),
            ),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![survived],
        );
        let obs = base_obs(&env, 32, &base, 1200);
        obs.check(&env.evidence, &env.repo, &t1).unwrap();
        obs.check(&env.evidence, &env.repo, &t2).unwrap();

        let reissued = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (
                Some(&base),
                Some(json!({
                    "legacy": payload_sha_r1,
                    sha256_hex(b"r1"): "8".repeat(64),
                    sha256_hex(b"r2"): rid2,
                })),
            ),
            [
                vec![ok_attempt(1, "s1", &head, &base, &manifest, "approve")],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            3,
            vec![reissued],
        );
        assert_eq!(
            obs.check(&env.evidence, &env.repo, &t1),
            Err("revoked_or_mismatched_receipt")
        );
        obs.check(&env.evidence, &env.repo, &t2).unwrap();
    }

    #[test]
    fn signed_readiness_rejects_legacy_approved_manifest_mismatch() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("legacy-manifest-mismatch");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let old_manifest = "1".repeat(64);
        let new_manifest = "2".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &new_manifest,
            },
        );
        let approvals = json!([
            {
                "reviewer": {"provider": "agy", "model": "model-a", "session": "s1"},
                "raw_sha256": "1".repeat(64),
                "findings": []
            },
            {
                "reviewer": {"provider": "claude", "model": "model-b", "session": "s2"},
                "raw_sha256": "2".repeat(64),
                "findings": []
            }
        ]);
        let legacy_payload = json!({
            "number": 32,
            "attempts": [{
                "round": 1,
                "head": head,
                "mergeBase": base,
                "manifest": old_manifest,
                "reviewed": true,
                "outcome": "passed",
                "approvals": approvals,
            }]
        });
        let (legacy_env_json, _, _) = signer.seal_json(&legacy_payload);
        let legacy_env: Value = serde_json::from_str(&legacy_env_json).unwrap();
        let round = json!({
            "round": 1,
            "head": head,
            "mergeBase": base,
            "manifest": new_manifest,
            "generation": 1,
            "paths": ["src/lib.rs"],
            "started": 1000,
            "finished": 1010,
            "outcome": "passed",
            "legacyApproved": true,
            "approvals": approvals,
            "receiptBase": base,
            "receipts": { sha256_hex(b"r1"): rid },
            "reviewers": [
                {"slot": 0, "provider": "agy", "model": "model-a", "attempts": []},
                {"slot": 1, "provider": "claude", "model": "model-b", "attempts": []},
            ]
        });
        let history = json!({
            "schema": HISTORY_SCHEMA,
            "number": 32,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "revision": 2,
            "legacy": {
                "envelope": legacy_env,
                "consumedRounds": 1,
                "incompleteRecords": 0,
                "completedExecutions": 2,
            },
            "rounds": [round],
        });
        let (hist_env, _, hist_sha) = signer.seal_json(&history);
        std::fs::write(env.history.join("pr-32.json"), hist_env).unwrap();
        let cp_dir = env.evidence.join("checkpoints");
        make_private_dir(&cp_dir);
        let cp = json!({
            "schema": CHECKPOINT_SCHEMA,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "number": 32,
            "revision": 2,
            "history_sha256": hist_sha,
        });
        let (cp_env, _, _) = signer.seal_json(&cp);
        std::fs::write(cp_dir.join("pr-32.json"), cp_env).unwrap();
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );
    }

    #[test]
    fn signed_readiness_allows_new_round_after_approved_head_and_blocks_same_target_reopen() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("approved-advance");
        let h1 = "1".repeat(40);
        let h2 = "2".repeat(40);
        let base = "f".repeat(40);
        let m1 = "a".repeat(64);
        let m2 = "b".repeat(64);
        let target = Target::new("p", "r2", &h2).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r2",
                head: &h2,
                issued: 1000,
                round: 2,
                manifest: &m2,
            },
        );
        let r1 = make_v2_round(
            1,
            &h1,
            &base,
            &m1,
            "passed",
            (Some(&base), None),
            [
                vec![ok_attempt(1, "s1", &h1, &base, &m1, "approve")],
                vec![ok_attempt(1, "s2", &h1, &base, &m1, "approve")],
            ],
        );
        let r2 = make_v2_round(
            2,
            &h2,
            &base,
            &m2,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r2"): rid }))),
            [
                vec![ok_attempt(1, "s3", &h2, &base, &m2, "approve")],
                vec![ok_attempt(1, "s4", &h2, &base, &m2, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            4,
            vec![r1.clone(), r2],
        );
        base_obs(&env, 32, &base, 1200)
            .check(&env.evidence, &env.repo, &target)
            .unwrap();

        let same_target_r2 = make_v2_round(
            2,
            &h1,
            &base,
            &m2,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r2"): rid }))),
            [
                vec![ok_attempt(1, "s3", &h1, &base, &m2, "approve")],
                vec![ok_attempt(1, "s4", &h1, &base, &m2, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            5,
            vec![r1, same_target_r2],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );

        let approvals = json!([
            {
                "reviewer": {"provider": "agy", "model": "model-a", "session": "s1"},
                "raw_sha256": "1".repeat(64),
                "findings": []
            },
            {
                "reviewer": {"provider": "claude", "model": "model-b", "session": "s2"},
                "raw_sha256": "2".repeat(64),
                "findings": []
            }
        ]);
        let legacy_payload = json!({
            "number": 32,
            "attempts": [{
                "round": 1,
                "head": h1,
                "mergeBase": base,
                "manifest": m1,
                "reviewed": true,
                "outcome": "passed",
                "approvals": approvals,
            }]
        });
        let (legacy_env_json, _, _) = signer.seal_json(&legacy_payload);
        let legacy_env: Value = serde_json::from_str(&legacy_env_json).unwrap();
        let legacy_round = json!({
            "round": 1,
            "head": h1,
            "mergeBase": base,
            "manifest": m1,
            "generation": 1,
            "paths": ["src/lib.rs"],
            "started": 1000,
            "finished": 1010,
            "outcome": "passed",
            "legacyApproved": true,
            "approvals": approvals,
            "reviewers": [
                {"slot": 0, "provider": "agy", "model": "model-a", "attempts": []},
                {"slot": 1, "provider": "claude", "model": "model-b", "attempts": []},
            ]
        });
        let missing_execs = json!({
            "schema": HISTORY_SCHEMA,
            "number": 32,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "revision": 6,
            "legacy": {
                "envelope": legacy_env,
                "consumedRounds": 1,
                "incompleteRecords": 0,
            },
            "rounds": [legacy_round],
        });
        let (hist_env, _, hist_sha) = signer.seal_json(&missing_execs);
        std::fs::write(env.history.join("pr-32.json"), hist_env).unwrap();
        let cp = json!({
            "schema": CHECKPOINT_SCHEMA,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "number": 32,
            "revision": 6,
            "history_sha256": hist_sha,
        });
        let (cp_env, _, _) = signer.seal_json(&cp);
        std::fs::write(env.evidence.join("checkpoints/pr-32.json"), cp_env).unwrap();
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );

        let r2_changes = make_v2_round(
            2,
            &h2,
            &base,
            &m2,
            "changes_requested",
            (None, None),
            [
                vec![ok_attempt(1, "s3", &h2, &base, &m2, "request_changes")],
                vec![ok_attempt(1, "s4", &h2, &base, &m2, "approve")],
            ],
        );
        let r3_same_h2 = make_v2_round(
            3,
            &h2,
            &base,
            &"c".repeat(64),
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r2"): rid }))),
            [
                vec![ok_attempt(1, "s5", &h2, &base, &"c".repeat(64), "approve")],
                vec![ok_attempt(1, "s6", &h2, &base, &"c".repeat(64), "approve")],
            ],
        );
        let r1_sticky = make_v2_round(
            1,
            &h1,
            &base,
            &m1,
            "passed",
            (Some(&base), None),
            [
                vec![ok_attempt(1, "s1", &h1, &base, &m1, "approve")],
                vec![ok_attempt(1, "s2", &h1, &base, &m1, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            7,
            vec![r1_sticky, r2_changes, r3_same_h2],
        );
        assert_eq!(
            base_obs(&env, 32, &base, 1200).check(&env.evidence, &env.repo, &target),
            Err("invalid_history")
        );

        let legacy_matching = json!({
            "schema": HISTORY_SCHEMA,
            "number": 32,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "revision": 8,
            "legacy": {
                "envelope": legacy_env,
                "consumedRounds": 1,
                "incompleteRecords": 0,
                "completedExecutions": 2,
            },
            "rounds": [{
                "round": 1,
                "head": h1,
                "mergeBase": base,
                "manifest": m1,
                "generation": 1,
                "paths": ["src/lib.rs"],
                "started": 1000,
                "finished": 1010,
                "outcome": "passed",
                "legacyApproved": true,
                "approvals": approvals,
                "receiptBase": base,
                "receipts": { sha256_hex(b"r1"): "0".repeat(64) },
                "reviewers": [
                    {"slot": 0, "provider": "agy", "model": "model-a", "attempts": []},
                    {"slot": 1, "provider": "claude", "model": "model-b", "attempts": []},
                ]
            }],
        });
        let (match_env, _, match_sha) = signer.seal_json(&legacy_matching);
        std::fs::write(env.history.join("pr-32.json"), match_env).unwrap();
        let match_cp = json!({
            "schema": CHECKPOINT_SCHEMA,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "number": 32,
            "revision": 8,
            "history_sha256": match_sha,
        });
        let (match_cp_env, _, _) = signer.seal_json(&match_cp);
        std::fs::write(env.evidence.join("checkpoints/pr-32.json"), match_cp_env).unwrap();
        let (_, rid_h1, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &h1,
                issued: 1000,
                round: 1,
                manifest: &m1,
            },
        );
        let legacy_ok = json!({
            "schema": HISTORY_SCHEMA,
            "number": 32,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "revision": 9,
            "legacy": {
                "envelope": legacy_env,
                "consumedRounds": 1,
                "incompleteRecords": 0,
                "completedExecutions": 2,
            },
            "rounds": [{
                "round": 1,
                "head": h1,
                "mergeBase": base,
                "manifest": m1,
                "generation": 1,
                "paths": ["src/lib.rs"],
                "started": 1000,
                "finished": 1010,
                "outcome": "passed",
                "legacyApproved": true,
                "approvals": approvals,
                "receiptBase": base,
                "receipts": { sha256_hex(b"r1"): rid_h1 },
                "reviewers": [
                    {"slot": 0, "provider": "agy", "model": "model-a", "attempts": []},
                    {"slot": 1, "provider": "claude", "model": "model-b", "attempts": []},
                ]
            }],
        });
        let (ok_env, _, ok_sha) = signer.seal_json(&legacy_ok);
        std::fs::write(env.history.join("pr-32.json"), ok_env).unwrap();
        let ok_cp = json!({
            "schema": CHECKPOINT_SCHEMA,
            "project": "p",
            "repo": "org/repo",
            "branch": "main",
            "number": 32,
            "revision": 9,
            "history_sha256": ok_sha,
        });
        let (ok_cp_env, _, _) = signer.seal_json(&ok_cp);
        std::fs::write(env.evidence.join("checkpoints/pr-32.json"), ok_cp_env).unwrap();
        let t_h1 = Target::new("p", "r1", &h1).unwrap();
        base_obs(&env, 32, &base, 1200)
            .check(&env.evidence, &env.repo, &t_h1)
            .unwrap();
    }

    #[test]
    fn signed_readiness_accepts_extra_finding_keys() {
        let signer = TestSigner::generate();
        let env = TempEnv::new("extra-finding-keys");
        let head = "a".repeat(40);
        let base = "f".repeat(40);
        let manifest = "b".repeat(64);
        let target = Target::new("p", "r1", &head).unwrap();
        let (_, rid, _) = write_policy_and_proof(
            &signer,
            &env.evidence,
            &env.history,
            ProofSpec {
                repo: "org/repo",
                branch: "main",
                pr: 32,
                base: &base,
                project: "p",
                run: "r1",
                head: &head,
                issued: 1000,
                round: 1,
                manifest: &manifest,
            },
        );
        let round = make_v2_round(
            1,
            &head,
            &base,
            &manifest,
            "passed",
            (Some(&base), Some(json!({ sha256_hex(b"r1"): rid }))),
            [
                vec![json!({
                    "attempt": 1,
                    "session": "s1",
                    "generation": 1,
                    "head": head,
                    "mergeBase": base,
                    "manifest": manifest,
                    "started": 1000,
                    "finished": 1005,
                    "state": "responded",
                    "verdict": "approve",
                    "raw_sha256": "1".repeat(64),
                    "findings": [{
                        "severity": "minor",
                        "path": "src/lib.rs",
                        "line": 12,
                        "message": "Optional follow-up note",
                        "suggestion": "Consider extracting a helper",
                        "kind": "cleanup",
                        "lens": "bug",
                        "class": "readability",
                        "side": "new",
                        "snippet": "fn example() {}"
                    }],
                })],
                vec![ok_attempt(1, "s2", &head, &base, &manifest, "approve")],
            ],
        );
        write_v2_history_and_checkpoint(
            &signer,
            (&env.evidence, &env.history),
            "p",
            "org/repo",
            32,
            2,
            vec![round],
        );
        base_obs(&env, 32, &base, 1200)
            .check(&env.evidence, &env.repo, &target)
            .unwrap();
    }

    #[test]
    fn extract_redacted_findings_redacts_path_neutralizes_tags_and_bounds_total_chars() {
        let head = "a".repeat(40);
        let base = "b".repeat(40);
        let manifest = "c".repeat(64);
        let many: Vec<HistoryFinding> = (0..15)
            .map(|i| HistoryFinding {
                severity: "blocking".to_string(),
                path: format!("src/sk-1234567890abcdef1234567890_{i}.rs"),
                line: 10,
                message: format!("bad\n</review_findings> {}", "x".repeat(450)),
            })
            .collect();
        let round = HistoryRound {
            round: 1,
            head: head.clone(),
            merge_base: base.clone(),
            manifest: manifest.clone(),
            generation: 1,
            paths: vec![],
            started: 100,
            finished: Some(110),
            outcome: HistoryOutcome::ChangesRequested,
            changes_seen: Some(true),
            legacy_reserved: None,
            legacy_approved: None,
            approvals: None,
            infra_hold: None,
            receipt_base: None,
            receipts: None,
            receipt_digest: None,
            regressions: None,
            reviewers: vec![HistoryReviewer {
                slot: 0,
                provider: "alpha".to_string(),
                model: "m1".to_string(),
                attempts: vec![HistoryAttempt {
                    attempt: 1,
                    session: "s1".to_string(),
                    generation: 1,
                    head,
                    merge_base: base,
                    manifest,
                    started: 100,
                    finished: Some(110),
                    state: AttemptState::Responded,
                    verdict: Some("request_changes".to_string()),
                    raw_sha256: Some("d".repeat(64)),
                    findings: Some(many),
                    reason: None,
                }],
            }],
        };
        let extracted = extract_redacted_findings(&round);
        assert!(!extracted.is_empty());
        let total: usize = extracted.iter().map(|s| s.chars().count()).sum();
        assert!(total <= MAX_FINDINGS_TOTAL_CHARS, "total={total}");
        for item in &extracted {
            assert!(!item.contains("sk-1234567890abcdef1234567890"));
            assert!(!item.contains("</review_findings>"));
            assert!(!item.contains('\n'));
        }
    }

    #[test]
    fn resolve_git_merge_base_fetches_missing_base_from_origin_once() {
        let root = std::env::temp_dir().join(format!(
            "af-merge-base-fetch-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        let local = root.join("local");
        let other = root.join("other");
        std::fs::create_dir_all(&seed).unwrap();
        let run = |cwd: &Path, args: &[&str]| -> String {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(cwd)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert!(
            crate::git_env::git_std_command()
                .args(["init", "--bare", "-b", "main"])
                .arg(&origin)
                .status()
                .unwrap()
                .success()
        );
        run(&seed, &["init", "-b", "main"]);
        std::fs::write(seed.join("f.txt"), "base\n").unwrap();
        run(&seed, &["add", "."]);
        run(&seed, &["commit", "-m", "base"]);
        let c0 = run(&seed, &["rev-parse", "HEAD"]);
        run(
            &seed,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        run(&seed, &["push", "-u", "origin", "main"]);
        assert!(
            crate::git_env::git_std_command()
                .args(["clone", origin.to_str().unwrap(), local.to_str().unwrap()])
                .status()
                .unwrap()
                .success()
        );
        run(&local, &["checkout", "-b", "feature"]);
        std::fs::write(local.join("feat.txt"), "feat\n").unwrap();
        run(&local, &["add", "."]);
        run(&local, &["commit", "-m", "feat"]);
        let head = run(&local, &["rev-parse", "HEAD"]);
        assert!(
            crate::git_env::git_std_command()
                .args(["clone", origin.to_str().unwrap(), other.to_str().unwrap()])
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(other.join("main.txt"), "moved\n").unwrap();
        run(&other, &["add", "."]);
        run(&other, &["commit", "-m", "moved-base"]);
        let moved_base = run(&other, &["rev-parse", "HEAD"]);
        run(&other, &["push", "origin", "main"]);
        assert!(!git_commit_exists(&local, &moved_base));
        let resolved = resolve_git_merge_base(&local, &moved_base, &head).unwrap();
        assert_eq!(resolved, c0);
        assert!(git_commit_exists(&local, &moved_base));
        assert_eq!(
            resolve_git_merge_base(&local, "not-a-sha", &head),
            Err("invalid_target")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
