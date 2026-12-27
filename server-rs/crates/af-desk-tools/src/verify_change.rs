use crate::completion_report::{
    CommandOutput, CommandRunner, CommandSpec, ProcessCommandRunner, ReportOptions,
    ensure_clean_working_tree, generate_scoped_report, run_git_raw, run_git_trimmed,
};
use af_journey_runner::schema::{JourneyTier, StepTier, parse_and_validate_journey};
use af_review_gate::{
    git_io::{load_git_diff_and_paths, load_policy_from_base_blob, resolve_commit_sha},
    manifest::{DiffIntegrity, ManifestBuildInput, ReviewManifest, build_manifest},
    policy::DEFAULT_POLICY_REL_PATH,
    readiness::{DIRECTORY_ENV, Target, private_directory, review_pair_with_round_state},
    rounds::{RoundStage, RoundState},
    sha256_hex,
    submission::{
        Finding, FindingKind, FindingRecord, FindingState, Lens, Severity, Side,
        compute_finding_id, parse_submission_json,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const USAGE: &str = "verify-change [--round N] --plan <base-ref> | verify-change [--round N] [--managed] <base-ref> <project> <run> <left.json> <right.json>";
const MANAGED_EXECUTION_SCHEMA: &str = "af-local-review-execution/1";
const MAX_MANAGED_INPUT_BYTES: usize = 64 * 1024;
const MAX_HISTORY_BYTES: usize = 32 * 1024 * 1024;
const MAX_EXECUTION_ATTEMPTS: u8 = 2;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HistoryEnvelope {
    payload: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedReviewer {
    slot: u8,
    attempt: u8,
    session: String,
    #[serde(rename = "submissionDigest")]
    submission_digest: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedExecution {
    schema: String,
    number: u64,
    project: String,
    run: String,
    round: u8,
    head: String,
    #[serde(rename = "mergeBase")]
    merge_base: String,
    manifest: String,
    generation: u64,
    #[serde(rename = "historyRevision")]
    history_revision: u64,
    #[serde(rename = "historyDigest")]
    history_digest: String,
    #[serde(rename = "historyPath")]
    history_path: Option<String>,
    reviewers: [ManagedReviewer; 2],
}

#[derive(Debug, PartialEq, Eq)]
enum CliAction<'a> {
    Plan {
        round: u8,
        base: &'a str,
    },
    Verify {
        round: u8,
        managed: bool,
        args: [&'a str; 5],
    },
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_round(value: &str) -> Result<u8, String> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid_round".into());
    }
    let n = value.parse::<u8>().map_err(|_| "invalid_round")?;
    if !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&n) {
        return Err("invalid_round".into());
    }
    Ok(n)
}

fn parse_cli_args(args: &[String]) -> Result<CliAction<'_>, String> {
    let mut round: Option<u8> = None;
    let mut managed = false;
    let mut plan = false;
    let mut positional: Vec<&str> = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "--round" {
            if round.is_some() {
                return Err("duplicate_round".into());
            }
            let value = args.get(idx + 1).ok_or("invalid_round")?;
            round = Some(parse_round(value)?);
            idx += 2;
        } else if arg == "--managed" {
            if managed {
                return Err("duplicate_managed_flag".into());
            }
            managed = true;
            idx += 1;
        } else if arg == "--plan" {
            if plan {
                return Err(USAGE.into());
            }
            plan = true;
            idx += 1;
        } else if arg.starts_with("--") {
            return Err(USAGE.into());
        } else {
            positional.push(arg);
            idx += 1;
        }
    }
    if plan {
        if managed || positional.len() != 1 {
            return Err(USAGE.into());
        }
        return Ok(CliAction::Plan {
            round: round.unwrap_or(1),
            base: positional[0],
        });
    }
    if managed && round.is_none() {
        return Err("managed_round_required".into());
    }
    if positional.len() != 5 {
        return Err(USAGE.into());
    }
    Ok(CliAction::Verify {
        round: round.unwrap_or(1),
        managed,
        args: [
            positional[0],
            positional[1],
            positional[2],
            positional[3],
            positional[4],
        ],
    })
}

fn read_managed_input(reader: impl Read) -> Result<ManagedExecution, String> {
    let mut buf = Vec::new();
    reader
        .take((MAX_MANAGED_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "invalid_managed_execution")?;
    if buf.is_empty() || buf.len() > MAX_MANAGED_INPUT_BYTES {
        return Err("invalid_managed_execution".into());
    }
    serde_json::from_slice(&buf).map_err(|_| "invalid_managed_execution".into())
}

fn resolve_managed_history_path(
    managed: &ManagedExecution,
    root: &Path,
) -> Result<PathBuf, String> {
    let path = if let Some(raw) = managed.history_path.as_deref() {
        let p = PathBuf::from(raw);
        if raw.is_empty() || !p.is_absolute() {
            return Err("invalid_history_path".into());
        }
        p
    } else {
        let home = env::var_os("HOME").ok_or("missing_history_directory")?;
        let home_path = PathBuf::from(home);
        if !home_path.is_absolute() {
            return Err("missing_history_directory".into());
        }
        home_path
            .join(".local")
            .join("state")
            .join("agent-flow")
            .join("afdesk")
            .join(sha256_hex(managed.project.as_bytes()))
            .join(format!("pr-{}.json", managed.number))
    };
    let meta = path.symlink_metadata().map_err(|_| "missing_history")?;
    if !meta.is_file() || meta.len() > MAX_HISTORY_BYTES as u64 {
        return Err("invalid_history".into());
    }
    let canonical = path.canonicalize().map_err(|_| "invalid_history")?;
    let canonical_root = root
        .canonicalize()
        .map_err(|_| "invalid_working_directory")?;
    if canonical.starts_with(canonical_root) {
        return Err("invalid_history_path".into());
    }
    Ok(canonical)
}

fn read_and_verify_managed_history(
    managed: &ManagedExecution,
    root: &Path,
    drift_err: &str,
) -> Result<Value, String> {
    let path = resolve_managed_history_path(managed, root)?;
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|f| {
            f.take((MAX_HISTORY_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "unreadable_history")?;
    if bytes.len() > MAX_HISTORY_BYTES {
        return Err("oversized_history".into());
    }
    let envelope: HistoryEnvelope =
        serde_json::from_slice(&bytes).map_err(|_| "invalid_history")?;
    let actual_digest = sha256_hex(&bytes);
    let payload: Value = serde_json::from_str(&envelope.payload).map_err(|_| "invalid_history")?;
    if payload.get("number").and_then(Value::as_u64) != Some(managed.number)
        || payload.get("project").and_then(Value::as_str) != Some(managed.project.as_str())
    {
        return Err("invalid_history".into());
    }
    let Some(last_round) = payload
        .get("rounds")
        .and_then(Value::as_array)
        .and_then(|rounds| rounds.last())
    else {
        return Err("invalid_history".into());
    };
    if last_round.get("generation").and_then(Value::as_u64) != Some(managed.generation) {
        return Err("managed_generation_mismatch".into());
    }
    if last_round.get("round").and_then(Value::as_u64) != Some(u64::from(managed.round)) {
        return Err("managed_round_mismatch".into());
    }
    if payload.get("revision").and_then(Value::as_u64) != Some(managed.history_revision)
        || actual_digest != managed.history_digest
    {
        return Err(drift_err.into());
    }
    Ok(payload)
}

fn verify_managed_history_file(
    managed: &ManagedExecution,
    root: &Path,
    drift_err: &str,
) -> Result<(), String> {
    read_and_verify_managed_history(managed, root, drift_err).map(|_| ())
}

fn parse_history_severity(raw: &str) -> Result<Severity, String> {
    match raw {
        "blocking" => Ok(Severity::Blocking),
        "major" => Ok(Severity::Major),
        "minor" => Ok(Severity::Minor),
        _ => Err("invalid_history".into()),
    }
}

fn is_valid_history_failure_reason(reason: &str) -> bool {
    matches!(
        reason,
        "spawn_failed"
            | "timeout"
            | "nonzero_exit"
            | "terminated_by_signal"
            | "output_limit"
            | "malformed_json"
            | "incomplete_json"
            | "invalid_verdict"
            | "invalid_finding"
            | "head_mismatch"
            | "merge_base_mismatch"
            | "manifest_mismatch"
            | "round_mismatch"
            | "interrupted"
            | "target_changed"
    )
}

fn is_gate_rejection_reason(reason: &str) -> bool {
    matches!(
        reason,
        "malformed_json"
            | "incomplete_json"
            | "invalid_verdict"
            | "invalid_finding"
            | "head_mismatch"
            | "merge_base_mismatch"
            | "manifest_mismatch"
            | "round_mismatch"
    )
}

fn parse_history_sha(raw: &Value) -> Result<String, String> {
    let s = raw
        .as_str()
        .map(str::to_ascii_lowercase)
        .ok_or("invalid_history")?;
    if !is_lower_hex(&s, 40) {
        return Err("invalid_history".into());
    }
    Ok(s)
}

fn parse_history_finding(raw: &Value) -> Result<Finding, String> {
    let sev_raw = raw
        .get("severity")
        .and_then(Value::as_str)
        .ok_or("invalid_history")?;
    let severity = parse_history_severity(sev_raw)?;
    let path = raw
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("invalid_history")?;
    let line = raw
        .get("line")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n >= 1)
        .ok_or("invalid_history")?;
    let message = raw
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("invalid_history")?;
    Ok(Finding {
        severity,
        kind: FindingKind::Defect,
        lens: Lens::Bug,
        path: Some(path.to_string()),
        line: Some(line),
        side: Side::New,
        snippet: None,
        class: None,
        message: message.to_string(),
    })
}

enum ParsedHistoryAttempt {
    Reserved,
    Failed {
        reason: String,
    },
    Responded {
        session: Option<String>,
        head: String,
        merge_base: String,
        verdict: String,
        findings: Vec<Finding>,
    },
}

struct OrderedHistoryAttempt {
    started: i64,
    attempt_num: u64,
    slot: u64,
    parsed: ParsedHistoryAttempt,
}

fn parse_history_attempt(
    attempt: &Value,
    default_slot: u64,
) -> Result<OrderedHistoryAttempt, String> {
    let state = attempt
        .get("state")
        .and_then(Value::as_str)
        .ok_or("invalid_history")?;
    let started = attempt.get("started").and_then(Value::as_i64).unwrap_or(0);
    let attempt_num = attempt.get("attempt").and_then(Value::as_u64).unwrap_or(0);
    let parsed = match state {
        "reserved" => ParsedHistoryAttempt::Reserved,
        "failed" => {
            let reason = attempt
                .get("reason")
                .and_then(Value::as_str)
                .filter(|r| is_valid_history_failure_reason(r))
                .ok_or("invalid_history")?;
            ParsedHistoryAttempt::Failed {
                reason: reason.to_string(),
            }
        }
        "responded" => {
            let head = parse_history_sha(attempt.get("head").ok_or("invalid_history")?)?;
            let merge_base = parse_history_sha(attempt.get("mergeBase").ok_or("invalid_history")?)?;
            let verdict = attempt
                .get("verdict")
                .and_then(Value::as_str)
                .filter(|v| matches!(*v, "approve" | "request_changes"))
                .ok_or("invalid_history")?;
            let raw_findings = attempt
                .get("findings")
                .and_then(Value::as_array)
                .ok_or("invalid_history")?;
            let mut findings = Vec::with_capacity(raw_findings.len());
            for item in raw_findings {
                findings.push(parse_history_finding(item)?);
            }
            let session = attempt
                .get("session")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            ParsedHistoryAttempt::Responded {
                session,
                head,
                merge_base,
                verdict: verdict.to_string(),
                findings,
            }
        }
        _ => return Err("invalid_history".into()),
    };
    Ok(OrderedHistoryAttempt {
        started,
        attempt_num,
        slot: default_slot,
        parsed,
    })
}

fn round_state_from_history(
    payload: &Value,
    manifest: &ReviewManifest,
    current_head: &str,
    current_sessions: Option<[&str; 2]>,
) -> Result<(RoundState, bool), String> {
    let rounds = payload
        .get("rounds")
        .and_then(Value::as_array)
        .filter(|r| !r.is_empty())
        .ok_or("invalid_history")?;
    let current_head_lower = current_head.to_ascii_lowercase();
    let current_base_lower = manifest.base_sha.to_ascii_lowercase();
    let opened_rounds = rounds
        .len()
        .max(usize::from(manifest.round))
        .min(usize::from(u8::MAX)) as u8;

    let mut state = RoundState {
        stage: RoundStage::Reviewing,
        current_head_sha: Some(current_head_lower.clone()),
        manifest_head_sha: Some(manifest.head_sha.clone()),
        round: manifest.round,
        opened_rounds,
        rejections_in_round: 0,
        ..RoundState::default()
    };

    let mut seen_open_ids = BTreeSet::new();
    let mut saw_changes_seen = false;
    let last_idx = rounds.len() - 1;

    for (idx, round_val) in rounds.iter().enumerate() {
        let is_last_round = idx == last_idx;
        let round_num = round_val
            .get("round")
            .and_then(Value::as_u64)
            .and_then(|n| u8::try_from(n).ok())
            .filter(|&n| n >= 1)
            .ok_or("invalid_history")?;
        let round_head = parse_history_sha(round_val.get("head").ok_or("invalid_history")?)?;
        let _round_base = parse_history_sha(round_val.get("mergeBase").ok_or("invalid_history")?)?;
        let reviewers = round_val
            .get("reviewers")
            .and_then(Value::as_array)
            .filter(|r| r.len() == 2)
            .ok_or("invalid_history")?;

        if !is_last_round {
            if !state.reviewed_heads.iter().any(|h| h == &round_head) {
                state.reviewed_heads.push(round_head);
            }
            if let Some(paths) = round_val.get("paths").and_then(Value::as_array) {
                for p in paths.iter().filter_map(Value::as_str) {
                    if !p.is_empty() {
                        state.known_pr_paths.insert(p.to_string());
                        if round_num == 1 {
                            state.round1_paths.insert(p.to_string());
                        }
                    }
                }
            }
        }

        let mut ordered_attempts = Vec::new();
        for (rv_idx, rv) in reviewers.iter().enumerate() {
            let slot = rv
                .get("slot")
                .and_then(Value::as_u64)
                .unwrap_or(rv_idx as u64);
            let attempts = rv
                .get("attempts")
                .and_then(Value::as_array)
                .ok_or("invalid_history")?;
            for attempt in attempts {
                ordered_attempts.push(parse_history_attempt(attempt, slot)?);
            }
        }
        ordered_attempts.sort_by_key(|a| (a.started, a.attempt_num, a.slot));

        let mut rejections_in_round: u8 = 0;
        for entry in ordered_attempts {
            match entry.parsed {
                ParsedHistoryAttempt::Reserved => {}
                ParsedHistoryAttempt::Failed { reason } => {
                    if is_last_round && is_gate_rejection_reason(&reason) {
                        rejections_in_round = rejections_in_round.saturating_add(1);
                    }
                }
                ParsedHistoryAttempt::Responded {
                    session,
                    head,
                    merge_base,
                    verdict,
                    findings,
                } => {
                    if !is_last_round && !state.reviewed_heads.iter().any(|h| h == &head) {
                        state.reviewed_heads.push(head.clone());
                    }
                    let is_current_submission = is_last_round
                        && current_sessions.is_some_and(|pair| {
                            session.as_deref().is_some_and(|s| pair.contains(&s))
                        });
                    if is_last_round
                        && (verdict == "request_changes"
                            || findings.iter().any(Finding::is_blocking_severity))
                    {
                        rejections_in_round = 0;
                        saw_changes_seen = true;
                    }
                    if !is_current_submission
                        && head == current_head_lower
                        && merge_base == current_base_lower
                    {
                        for finding in findings {
                            if !finding.blocks_unresolved_approval() {
                                continue;
                            }
                            let fid = compute_finding_id(&finding);
                            if seen_open_ids.insert(fid.clone()) {
                                state.open_findings.push(FindingRecord {
                                    finding_id: fid,
                                    path: finding.path,
                                    severity: finding.severity,
                                    kind: finding.kind,
                                    lens: finding.lens,
                                    first_round: round_num,
                                    age: Default::default(),
                                    corroborated_by: 1,
                                    state: FindingState::Open,
                                    outcome: None,
                                    closed_by: None,
                                    reason_sha256: None,
                                    repeats: 0,
                                });
                            }
                        }
                    }
                }
            }
        }

        if is_last_round {
            if round_val.get("changesSeen").and_then(Value::as_bool) == Some(true) {
                saw_changes_seen = true;
            }
            state.rejections_in_round = rejections_in_round;
        }
    }

    Ok((state, saw_changes_seen))
}

fn validate_managed_execution(
    managed: &ManagedExecution,
    cli_round: u8,
    project: &str,
    run: &str,
    head: &str,
    m: &ReviewManifest,
    submissions: [&str; 2],
) -> Result<(), String> {
    if managed.schema != MANAGED_EXECUTION_SCHEMA
        || managed.number == 0
        || managed.project != project
        || managed.run != run
        || managed.generation == 0
        || managed.history_revision == 0
        || !is_lower_hex(&managed.history_digest, 64)
    {
        return Err("invalid_managed_execution".into());
    }
    if managed.round != cli_round
        || !(1..=af_review_gate::rounds::MAX_REVIEW_ROUNDS).contains(&managed.round)
        || managed.round != m.round
    {
        return Err("managed_round_mismatch".into());
    }
    let head_lower = head.to_ascii_lowercase();
    let base_lower = m.base_sha.to_ascii_lowercase();
    let manifest_sha = m.canonical_sha256();
    if !is_lower_hex(&managed.head, 40)
        || !is_lower_hex(&managed.merge_base, 40)
        || !is_lower_hex(&managed.manifest, 64)
        || managed.head != head_lower
        || managed.merge_base != base_lower
        || managed.manifest != manifest_sha
    {
        return Err("managed_target_mismatch".into());
    }
    let r0 = &managed.reviewers[0];
    let r1 = &managed.reviewers[1];
    if r0.slot == r1.slot || r0.slot > 1 || r1.slot > 1 {
        return Err("invalid_managed_execution".into());
    }
    for r in [&r0, &r1] {
        if !(1..=MAX_EXECUTION_ATTEMPTS).contains(&r.attempt) {
            return Err("execution_budget_exceeded".into());
        }
        if r.session.trim().is_empty()
            || r.session.trim() != r.session
            || !is_lower_hex(&r.submission_digest, 64)
        {
            return Err("invalid_managed_execution".into());
        }
    }
    if r0.session == r1.session || r0.submission_digest == r1.submission_digest {
        return Err("independent_reviews_required".into());
    }
    let parsed_sessions = [
        parse_submission_json(submissions[0])
            .map_err(|_| "invalid_review")?
            .reviewer
            .session,
        parse_submission_json(submissions[1])
            .map_err(|_| "invalid_review")?
            .reviewer
            .session,
    ];
    let file_digests = [
        sha256_hex(submissions[0].as_bytes()),
        sha256_hex(submissions[1].as_bytes()),
    ];
    for r in [r0, r1] {
        let idx = usize::from(r.slot);
        if parsed_sessions[idx].trim() != r.session || file_digests[idx] != r.submission_digest {
            return Err("managed_submission_mismatch".into());
        }
    }
    Ok(())
}

fn manifest(root: &Path, base_ref: &str, head: &str, round: u8) -> Result<ReviewManifest, String> {
    ensure_clean_working_tree(root)?;
    let base_tip = resolve_commit_sha(root, base_ref)?;
    let base = run_git_trimmed(root, &["merge-base", &base_tip, head])?;
    if base == head {
        return Err("empty_change".into());
    }
    let policy = load_policy_from_base_blob(root, &base, DEFAULT_POLICY_REL_PATH)?;
    let diff = load_git_diff_and_paths(root, &base, &base, head, Some(8 * 1024 * 1024))?;
    let m = build_manifest(&ManifestBuildInput {
        base_sha: &base,
        head_sha: head,
        range_base_sha: &base,
        round,
        diff_text: &diff.diff_text,
        expected_paths: Some(&diff.expected_paths),
        diff_truncated: diff.truncated,
        policy: &policy.policy,
        policy_sha256: Some(&policy.policy_sha256),
    });
    if m.integrity != DiffIntegrity::Complete || m.reviewable_paths().is_empty() {
        return Err("incomplete_or_empty_diff".into());
    }
    if !m.secret_excluded_paths().is_empty() || !m.policy_paths_touched.is_empty() {
        return Err("human_review_required".into());
    }
    Ok(m)
}

fn regressions(root: &Path, sha: &str) -> Result<BTreeSet<String>, String> {
    let files = run_git_raw(
        root,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            "-z",
            sha,
            "--",
            "tests/journeys/regression/",
        ],
    )?;
    Ok(files
        .split_terminator('\0')
        .filter(|p| p.ends_with(".journey.json") && !p.ends_with("/TEMPLATE.journey.json"))
        .map(String::from)
        .collect())
}

fn checked_output(root: &Path, path: &str, out: &str) -> Result<(), String> {
    let invalid = || format!("missing_or_mismatched_steps: {path}");
    let raw = fs::read_to_string(root.join(path)).map_err(|_| invalid())?;
    let spec = parse_and_validate_journey(&raw).map_err(|_| invalid())?;
    let expected = spec
        .steps
        .iter()
        .filter(|step| step.tier != StepTier::T1)
        .count();
    let result: Value = serde_json::from_str(out).map_err(|_| invalid())?;
    let reports = result["reports"].as_array().ok_or_else(invalid)?;
    if !spec.tiers.contains(&JourneyTier::T0Fake)
        || expected == 0
        || result["t0"] != "pass"
        || reports.len() != 1
        || reports[0]["id"] != spec.id
        || reports[0]["stepsExecuted"].as_u64() != Some(expected as u64)
    {
        return Err(invalid());
    }
    Ok(())
}

struct CheckedRunner<'a>(&'a mut dyn CommandRunner);
impl CommandRunner for CheckedRunner<'_> {
    fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
        let out = self.0.run(spec)?;
        if !out.succeeded() {
            return Err(format!("{} failed (exit {})", spec.id, out.exit_code));
        }
        if let Some(path) = spec.id.strip_prefix("journey:") {
            checked_output(&spec.cwd, path, &out.stdout)?;
        }
        Ok(out)
    }
}

fn submission(root: &Path, file: &str) -> Result<String, String> {
    let path = Path::new(file);
    let error = "invalid_review_file";
    let meta = path.symlink_metadata().map_err(|_| error)?;
    if !meta.is_file()
        || meta.len() > 1048576
        || path.canonicalize().map_err(|_| error)?.starts_with(root)
    {
        return Err(error.into());
    }
    let mut s = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(1048577).read_to_string(&mut s))
        .map_err(|_| error)?;
    if s.len() > 1048576 {
        return Err(error.into());
    }
    Ok(s)
}

struct VerifyParams<'a> {
    root: &'a Path,
    dir: &'a Path,
    args: [&'a str; 5],
    round: u8,
    managed: Option<&'a ManagedExecution>,
    target_dir: Option<PathBuf>,
}

fn verify_current_approvals_match_history(
    payload: &Value,
    binding: &ManagedExecution,
    manifest: &ReviewManifest,
    current_head: &str,
) -> Result<(), String> {
    let last_round = payload
        .get("rounds")
        .and_then(Value::as_array)
        .and_then(|rounds| rounds.last())
        .ok_or("invalid_history")?;
    if last_round.get("legacyApproved").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let reviewers = last_round
        .get("reviewers")
        .and_then(Value::as_array)
        .filter(|r| r.len() == 2)
        .ok_or("invalid_history")?;
    let current_head_lower = current_head.to_ascii_lowercase();
    let current_base_lower = manifest.base_sha.to_ascii_lowercase();

    for rv_binding in &binding.reviewers {
        let reviewer = reviewers
            .iter()
            .find(|rv| rv.get("slot").and_then(Value::as_u64) == Some(u64::from(rv_binding.slot)))
            .ok_or("managed_submission_mismatch")?;
        let attempts = reviewer
            .get("attempts")
            .and_then(Value::as_array)
            .ok_or("invalid_history")?;
        let matched = attempts.iter().any(|attempt| {
            if attempt.get("state").and_then(Value::as_str) != Some("responded") {
                return false;
            }
            if attempt.get("attempt").and_then(Value::as_u64) != Some(u64::from(rv_binding.attempt))
            {
                return false;
            }
            if attempt.get("session").and_then(Value::as_str) != Some(rv_binding.session.as_str()) {
                return false;
            }
            if attempt.get("generation").and_then(Value::as_u64) != Some(binding.generation) {
                return false;
            }
            let head_ok = attempt
                .get("head")
                .and_then(Value::as_str)
                .is_some_and(|h| h.eq_ignore_ascii_case(&current_head_lower));
            let base_ok = attempt
                .get("mergeBase")
                .and_then(Value::as_str)
                .is_some_and(|b| b.eq_ignore_ascii_case(&current_base_lower));
            if !head_ok || !base_ok {
                return false;
            }
            if attempt.get("verdict").and_then(Value::as_str) != Some("approve") {
                return false;
            }
            attempt
                .get("findings")
                .and_then(Value::as_array)
                .is_some_and(|findings| {
                    findings.iter().all(|f| {
                        !matches!(
                            f.get("severity").and_then(Value::as_str),
                            Some("blocking" | "major")
                        )
                    })
                })
        });
        if !matched {
            return Err("managed_submission_mismatch".into());
        }
    }
    Ok(())
}

fn verify_with_managed(
    params: VerifyParams<'_>,
    runner: &mut dyn CommandRunner,
    recheck_managed: &dyn Fn() -> Result<(), String>,
) -> Result<Value, String> {
    let VerifyParams {
        root,
        dir,
        args: [base, project, run, left, right],
        round,
        managed,
        target_dir,
    } = params;
    let head = resolve_commit_sha(root, "HEAD")?;
    let target = Target::new(project, run, &head)?;
    let dir = private_directory(dir, root)?;
    let path = target.path(&dir);
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|_| "lock_unavailable")?;
    lock.try_lock().map_err(|_| "verification_busy")?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("cannot_revoke_receipt".into()),
    }
    let m = manifest(root, base, &head, round)?;
    let left_raw = submission(root, left)?;
    let right_raw = submission(root, right)?;
    let (history_payload, round_state, has_changes_seen) = if let Some(binding) = managed {
        validate_managed_execution(
            binding,
            round,
            project,
            run,
            &head,
            &m,
            [&left_raw, &right_raw],
        )?;
        let history_payload =
            read_and_verify_managed_history(binding, root, "managed_history_mismatch")?;
        let current_sessions = [
            binding.reviewers[0].session.as_str(),
            binding.reviewers[1].session.as_str(),
        ];
        let (round_state, has_changes_seen) =
            round_state_from_history(&history_payload, &m, &head, Some(current_sessions))?;
        (Some(history_payload), round_state, has_changes_seen)
    } else {
        (None, RoundState::default(), false)
    };
    let pair = review_pair_with_round_state(&m, [&left_raw, &right_raw], &round_state)?;
    if managed.is_some() && has_changes_seen {
        return Err("review_requires_action".into());
    }
    if let (Some(binding), Some(payload)) = (managed, history_payload.as_ref()) {
        verify_current_approvals_match_history(payload, binding, &m, &head)?;
    }
    let suites = regressions(root, &head)?;
    let count = suites.len();
    if count == 0
        || !regressions(root, &m.base_sha)?.is_subset(&suites)
        || suites
            .iter()
            .any(|p| !root.join(p).symlink_metadata().is_ok_and(|m| m.is_file()))
    {
        return Err("missing_regressions".into());
    }
    let options = ReportOptions {
        repo_root: Some(root.to_owned()),
        base_ref: m.base_sha.clone(),
        cargo_target_dir: target_dir,
        strict: true,
        ..Default::default()
    };
    let report = generate_scoped_report(
        &options,
        &mut CheckedRunner(runner),
        Some(suites.into_iter().collect()),
    )?;
    if report.commit_sha != head
        || report.base_sha != m.base_sha
        || report.environment.runner_bin_sha256.is_none()
        || report.environment.server_bin_sha256.is_none()
        || report.summary.journeys_passed != count
        || report.commands.len() != count + 4
        || report
            .commands
            .iter()
            .any(|c| c.status != "executed" || c.exit_code != Some(0))
        || ![
            "lint",
            "policy_model",
            "check_model_drift",
            "build_server_and_runner",
        ]
        .iter()
        .all(|id| report.commands.iter().any(|c| c.id == *id))
    {
        return Err("incomplete_execution".into());
    }
    let bytes = serde_json::to_vec(&report).map_err(|_| "report_encoding")?;
    let receipt = pair.receipt(target, count, &bytes)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|_| "cannot_stage_receipt")?;
    tmp.write_all(&receipt)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| "receipt_write_failed")?;
    if resolve_commit_sha(root, "HEAD")? != head
        || manifest(root, base, &head, round)?.canonical_sha256() != m.canonical_sha256()
    {
        return Err("checkout_changed".into());
    }
    if let Some(binding) = managed {
        recheck_managed()?;
        verify_managed_history_file(binding, root, "history_changed")?;
    }
    tmp.persist(&path).map_err(|_| "cannot_publish_receipt")?;
    let mut result = json!({
        "head_sha": head,
        "base_sha": m.base_sha,
        "regressions": count,
        "receipt": path.file_name().and_then(|s| s.to_str()),
        "report_sha256": sha256_hex(&bytes),
    });
    if let Some(binding) = managed {
        let obj = result
            .as_object_mut()
            .ok_or_else(|| "report_encoding".to_string())?;
        obj.insert("round".into(), json!(binding.round));
        obj.insert("generation".into(), json!(binding.generation));
        obj.insert("manifest_sha256".into(), json!(binding.manifest));
        obj.insert("history_revision".into(), json!(binding.history_revision));
        obj.insert("history_digest".into(), json!(binding.history_digest));
    }
    Ok(result)
}

fn ensure_root(root: &Path) -> Result<(), String> {
    if !run_git_raw(root, &["rev-parse", "--show-prefix"])?
        .trim_end_matches(['\r', '\n'])
        .is_empty()
    {
        return Err("run_at_repo_root".into());
    }
    Ok(())
}

fn execute(args: &[String]) -> Result<Value, String> {
    let root = env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(|_| "invalid_working_directory")?;
    ensure_root(&root)?;
    match parse_cli_args(args)? {
        CliAction::Plan { round, base } => {
            let head = resolve_commit_sha(&root, "HEAD")?;
            let m = manifest(&root, base, &head, round)?;
            Ok(
                json!({"base_sha":m.base_sha,"head_sha":head,"manifest_sha256":m.canonical_sha256(),"round":m.round,"paths":m.reviewable_paths()}),
            )
        }
        CliAction::Verify {
            round,
            managed,
            args,
        } => {
            let binding = if managed {
                Some(read_managed_input(io::stdin().lock())?)
            } else {
                None
            };
            let binding_ref = binding.as_ref();
            verify_with_managed(
                VerifyParams {
                    root: &root,
                    dir: &PathBuf::from(
                        env::var_os(DIRECTORY_ENV).ok_or("missing_evidence_directory")?,
                    ),
                    args,
                    round,
                    managed: binding_ref,
                    target_dir: env::var_os("CARGO_TARGET_DIR").map(PathBuf::from),
                },
                &mut ProcessCommandRunner,
                &|| match binding_ref {
                    Some(b) => verify_managed_history_file(b, &root, "history_changed"),
                    None => Ok(()),
                },
            )
        }
    }
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if matches!(args,[flag] if flag=="--help" || flag=="-h") {
        let _ = writeln!(stdout, "{USAGE}");
        return 0;
    }
    match execute(args) {
        Ok(result) => {
            if writeln!(stdout, "{result}").is_ok() {
                0
            } else {
                1
            }
        }
        Err(error) => {
            let _ = writeln!(stderr, "verify-change: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn journey(tiers: &[&str]) -> String {
        let steps = tiers
            .iter()
            .enumerate()
            .map(|(i, tier)| {
                json!({
                    "id":format!("s{i}"), "tier":tier, "actor":"clientA", "intent":"read",
                    "api":{"method":"GET","path":"/api/snapshot","expectStatus":200}
                })
            })
            .collect::<Vec<_>>();
        json!({"schemaVersion":1,"id":"smoke","title":"run", "category":"regression",
            "ciBucket":"ci2","clients":["clientA"],"tiers":["T0_fake","T1_live"],"steps":steps})
        .to_string()
    }

    #[test]
    fn only_exact_nonempty_fake_step_counts_are_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let check = |tiers: &[&str], count: usize| {
            fs::write(dir.path().join("spec"), journey(tiers)).unwrap();
            let out = json!({"t0":"pass","reports":[{"id":"smoke","stepsExecuted":count}]});
            checked_output(dir.path(), "spec", &out.to_string()).is_ok()
        };
        let mixed = ["T0", "both", "T1"];
        let accepted: Vec<_> = (0..=3).filter(|n| check(&mixed, *n)).collect();
        assert_eq!(accepted, vec![2]);
        assert!(!check(&["T1"], 1));
        assert!(!check(&["unknown"], 1));
        assert!(!check(&[], 1));
    }

    struct Fixture<'a> {
        mode: &'static str,
        calls: &'a Cell<usize>,
    }

    impl CommandRunner for Fixture<'_> {
        fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
            self.calls.set(self.calls.get() + 1);
            if self.mode == "dirty" && spec.id.starts_with("journey:") {
                fs::write(spec.cwd.join("untracked"), b"changed").unwrap();
            }
            let count = match self.mode {
                "empty" => 0,
                "partial" => 1,
                "extra" => 3,
                _ => 2,
            };
            let id = if self.mode == "wrong" {
                "other"
            } else {
                "smoke"
            };
            let stdout =
                json!({"t0":"pass","reports":[{"id":id,"stepsExecuted":count}]}).to_string();
            Ok(CommandOutput {
                stdout,
                stderr: String::new(),
                exit_code: i32::from(spec.id == self.mode),
                terminated_by_signal: None,
            })
        }
    }

    struct RepoHarness {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        root: PathBuf,
        base: String,
        head: String,
        target_dir: PathBuf,
    }

    impl RepoHarness {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().canonicalize().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let root = dir.join("repo");
            fs::create_dir_all(root.join("tests/journeys/regression")).unwrap();
            fs::create_dir_all(root.join("tools")).unwrap();
            fs::write(
                root.join("tests/journeys/regression/test.journey.json"),
                journey(&["T0", "both", "T1"]),
            )
            .unwrap();
            fs::write(root.join("tools/ci-unrun-tests-pending.txt"), "").unwrap();
            let git = |args: &[&str]| run_git_raw(&root, args).unwrap().trim().to_string();
            git(&["init", "-q"]);
            git(&["config", "user.name", "Test"]);
            git(&["config", "user.email", "test@example.invalid"]);
            let commit = || {
                git(&["add", "."]);
                git(&["-c", "commit.gpgsign=false", "commit", "-qm", "test"]);
                git(&["rev-parse", "HEAD"])
            };
            let base = commit();
            fs::write(root.join("feature.rs"), "fn example() {}\n").unwrap();
            let head = commit();
            let target_dir = dir.join("target");
            let bins = target_dir.join("debug");
            fs::create_dir_all(&bins).unwrap();
            for bin in ["af-desk-server", "af-journey-runner"] {
                fs::write(
                    bins.join(format!("{bin}{}", env::consts::EXE_SUFFIX)),
                    b"fixture",
                )
                .unwrap();
            }
            Self {
                _tmp: tmp,
                dir,
                root,
                base,
                head,
                target_dir,
            }
        }

        fn write_review(
            &self,
            name: &str,
            id: &str,
            m: &ReviewManifest,
            verdict: &str,
        ) -> (String, String) {
            let body = json!({
                "reviewer": {"provider": id, "model": id, "session": id},
                "head_sha": self.head,
                "manifest_sha256": m.canonical_sha256(),
                "round": m.round,
                "verdict": verdict,
                "coverage": [{"path": "feature.rs", "state": {"status": "reviewed"}}],
            })
            .to_string();
            let p = self.dir.join(name);
            fs::write(&p, &body).unwrap();
            (p.to_str().unwrap().to_owned(), sha256_hex(body.as_bytes()))
        }

        fn history_round_with_attempts(
            &self,
            round: u8,
            generation: u64,
            attempt_a: u8,
            attempt_b: u8,
        ) -> Value {
            let head = self.head.to_ascii_lowercase();
            let base = self.base.to_ascii_lowercase();
            json!({
                "round": round,
                "generation": generation,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [{
                            "attempt": attempt_a,
                            "session": "alpha",
                            "generation": generation,
                            "started": 1,
                            "state": "responded",
                            "head": head,
                            "mergeBase": base,
                            "verdict": "approve",
                            "findings": []
                        }]
                    },
                    {
                        "slot": 1,
                        "attempts": [{
                            "attempt": attempt_b,
                            "session": "beta",
                            "generation": generation,
                            "started": 1,
                            "state": "responded",
                            "head": head,
                            "mergeBase": base,
                            "verdict": "approve",
                            "findings": []
                        }]
                    }
                ]
            })
        }

        fn history_round(&self, round: u8, generation: u64) -> Value {
            self.history_round_with_attempts(round, generation, 1, 1)
        }

        fn write_history_file(
            &self,
            name: &str,
            round: u8,
            generation: u64,
            revision: u64,
        ) -> (String, String) {
            let (path, digest) = self.write_history_payload(
                name,
                json!([self.history_round(round, generation)]),
                revision,
            );
            (path, digest)
        }

        fn write_history_payload(
            &self,
            name: &str,
            rounds: Value,
            revision: u64,
        ) -> (String, String) {
            let payload = json!({
                "schema": "af-local-review-history/2",
                "number": 7,
                "project": "desk",
                "repo": "org/desk",
                "branch": "main",
                "revision": revision,
                "rounds": rounds,
            })
            .to_string();
            let env = HistoryEnvelope {
                payload,
                signature: "fixture-sig".into(),
            };
            let bytes = serde_json::to_vec(&env).unwrap();
            let digest = sha256_hex(&bytes);
            let path = self.dir.join(name);
            fs::write(&path, bytes).unwrap();
            (path.to_str().unwrap().to_owned(), digest)
        }

        fn managed(
            &self,
            m: &ReviewManifest,
            attempt_a: u8,
            attempt_b: u8,
            digest_a: &str,
            digest_b: &str,
        ) -> ManagedExecution {
            let (history_path, history_digest) = self.write_history_payload(
                "history.json",
                json!([self.history_round_with_attempts(m.round, 1, attempt_a, attempt_b)]),
                4,
            );
            ManagedExecution {
                schema: MANAGED_EXECUTION_SCHEMA.into(),
                number: 7,
                project: "desk".into(),
                run: "r".into(),
                round: m.round,
                head: self.head.to_ascii_lowercase(),
                merge_base: m.base_sha.to_ascii_lowercase(),
                manifest: m.canonical_sha256(),
                generation: 1,
                history_revision: 4,
                history_digest,
                history_path: Some(history_path),
                reviewers: [
                    ManagedReviewer {
                        slot: 0,
                        attempt: attempt_a,
                        session: "alpha".into(),
                        submission_digest: digest_a.into(),
                    },
                    ManagedReviewer {
                        slot: 1,
                        attempt: attempt_b,
                        session: "beta".into(),
                        submission_digest: digest_b.into(),
                    },
                ],
            }
        }
    }

    #[test]
    fn verify_change_publishes_only_current_success_and_revokes_on_failure() {
        let h = RepoHarness::new();
        ensure_root(&h.root).unwrap();
        assert_eq!(
            ensure_root(&h.root.join("tools")).unwrap_err(),
            "run_at_repo_root"
        );
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        assert_ne!(
            m.canonical_sha256(),
            manifest(&h.root, &h.base, &h.head, 2)
                .unwrap()
                .canonical_sha256()
        );
        let (a, _) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, _) = h.write_review("beta", "beta", &m, "approve");
        let calls = Cell::new(0);
        let check = |mode| {
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: None,
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode,
                    calls: &calls,
                },
                &|| Ok(()),
            )
        };
        let target = Target::new("desk", "r", &h.head).unwrap();
        let path = target.path(&h.dir);
        for mode in [
            "build_server_and_runner",
            "empty",
            "wrong",
            "partial",
            "extra",
            "dirty",
        ] {
            assert_eq!(check("success").unwrap()["regressions"], 1);
            let bytes = fs::read(&path).unwrap();
            assert!(target.accepts(&bytes));
            assert!(!String::from_utf8(bytes).unwrap().contains("alpha"));
            assert!(check(mode).is_err());
            assert!(!path.exists());
        }
        fs::remove_file(h.root.join("untracked")).unwrap();
        check("success").unwrap();
        fs::write(&b, "{}").unwrap();
        assert!(check("success").is_err());
        assert!(!path.exists());
        assert!(private_directory(&h.root, &h.root).is_err());
    }

    #[test]
    fn review_round_accepts_only_one_through_three() {
        for valid in ["1", "2", "3"] {
            assert_eq!(parse_round(valid).unwrap(), valid.parse::<u8>().unwrap());
        }
        for invalid in ["", "0", "4", "12", "255", "256", "+1", " 1", "1 ", "abc"] {
            assert_eq!(parse_round(invalid).unwrap_err(), "invalid_round");
        }
    }

    #[test]
    fn managed_review_requires_explicit_round() {
        let args: Vec<String> = ["--managed", "main", "desk", "r", "left.json", "right.json"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(parse_cli_args(&args).unwrap_err(), "managed_round_required");
        let dup_round: Vec<String> = ["--round", "1", "--round", "2", "--plan", "main"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(parse_cli_args(&dup_round).unwrap_err(), "duplicate_round");
        let dup_managed: Vec<String> = [
            "--round",
            "1",
            "--managed",
            "--managed",
            "main",
            "desk",
            "r",
            "l",
            "r2",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            parse_cli_args(&dup_managed).unwrap_err(),
            "duplicate_managed_flag"
        );
    }

    #[test]
    fn execution_attempt_two_keeps_review_round_one() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "approve");
        let binding = h.managed(&m, 1, 2, &da, &db);
        let calls = Cell::new(0);
        let out = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 1,
                managed: Some(&binding),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(out["round"], 1);
        assert_eq!(out["generation"], 1);
        assert_eq!(out["history_revision"], 4);
        assert_eq!(out["history_digest"], binding.history_digest);
        assert!(calls.get() > 0);
    }

    #[test]
    fn attempt_index_cannot_replace_review_round() {
        let h = RepoHarness::new();
        let m1 = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m1, "approve");
        let (b, db) = h.write_review("beta", "beta", &m1, "approve");
        let binding = h.managed(&m1, 1, 2, &da, &db);
        let calls = Cell::new(0);
        let err = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 2,
                managed: Some(&binding),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| Ok(()),
        )
        .unwrap_err();
        assert_eq!(err, "managed_round_mismatch");
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn managed_review_rejects_incomplete_pair() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "request_changes");
        let binding = h.managed(&m, 1, 1, &da, &db);
        let calls = Cell::new(0);
        assert!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&binding),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .is_err()
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn managed_review_rejects_exhausted_history() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "approve");
        for bad_attempt in [0, 3] {
            let binding = h.managed(&m, 1, bad_attempt, &da, &db);
            let calls = Cell::new(0);
            let err = verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&binding),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .unwrap_err();
            assert_eq!(err, "execution_budget_exceeded");
            assert_eq!(calls.get(), 0);
        }
    }

    #[test]
    fn managed_review_rejects_stale_generation() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "approve");
        let mut binding = h.managed(&m, 1, 1, &da, &db);
        binding.generation = 0;
        let calls = Cell::new(0);
        assert_eq!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&binding),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .unwrap_err(),
            "invalid_managed_execution"
        );
        assert_eq!(calls.get(), 0);

        let mut wrong_head = h.managed(&m, 1, 1, &da, &db);
        wrong_head.head = "0".repeat(40);
        assert_eq!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&wrong_head),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .unwrap_err(),
            "managed_target_mismatch"
        );
        assert_eq!(calls.get(), 0);

        let mut stale_gen = h.managed(&m, 1, 1, &da, &db);
        let (advanced_path, _) = h.write_history_file("history-gen2.json", 1, 2, 5);
        stale_gen.history_path = Some(advanced_path);
        assert_eq!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&stale_gen),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .unwrap_err(),
            "managed_generation_mismatch"
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn managed_review_rejects_manifest_or_submission_substitution() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "approve");
        let binding = h.managed(&m, 1, 1, &da, &db);
        let (_, _) = h.write_review("beta", "gamma", &m, "approve");
        let calls = Cell::new(0);
        assert_eq!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a, &b],
                    round: 1,
                    managed: Some(&binding),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            )
            .unwrap_err(),
            "managed_submission_mismatch"
        );
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn approved_third_round_can_retry_regression() {
        let h = RepoHarness::new();
        let m3 = manifest(&h.root, &h.base, &h.head, 3).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m3, "approve");
        let (b, db) = h.write_review("beta", "beta", &m3, "approve");
        let binding = h.managed(&m3, 2, 2, &da, &db);
        let calls = Cell::new(0);
        let out = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 3,
                managed: Some(&binding),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(out["round"], 3);
        assert_eq!(out["regressions"], 1);
    }

    #[test]
    fn managed_history_changes_during_execution_prevent_publication() {
        let h = RepoHarness::new();
        let m = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a, da) = h.write_review("alpha", "alpha", &m, "approve");
        let (b, db) = h.write_review("beta", "beta", &m, "approve");
        let binding = h.managed(&m, 1, 1, &da, &db);
        let calls = Cell::new(0);
        let target = Target::new("desk", "r", &h.head).unwrap();
        let path = target.path(&h.dir);
        verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 1,
                managed: Some(&binding),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| Ok(()),
        )
        .unwrap();
        assert!(path.exists());
        let (mutated_path, _) = h.write_history_file("history-mut.json", 1, 1, 5);
        let mut drifted = binding;
        drifted.history_path = Some(mutated_path);
        let err = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 1,
                managed: Some(&drifted),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| verify_managed_history_file(&drifted, &h.root, "history_changed"),
        )
        .unwrap_err();
        assert_eq!(err, "managed_history_mismatch");
        assert!(!path.exists());

        let missing = h.managed(&m, 1, 1, &da, &db);
        fs::remove_file(missing.history_path.as_deref().unwrap()).unwrap();
        let err = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 1,
                managed: Some(&missing),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut Fixture {
                mode: "success",
                calls: &calls,
            },
            &|| verify_managed_history_file(&missing, &h.root, "history_changed"),
        )
        .unwrap_err();
        assert_eq!(err, "missing_history");
        assert!(!path.exists());

        struct MutatingRunner<'a> {
            target: PathBuf,
            calls: &'a Cell<usize>,
        }
        impl CommandRunner for MutatingRunner<'_> {
            fn run(&mut self, spec: &CommandSpec) -> Result<CommandOutput, String> {
                self.calls.set(self.calls.get() + 1);
                if spec.id.starts_with("journey:") {
                    let payload = json!({
                        "schema": "af-local-review-history/2",
                        "number": 7,
                        "project": "desk",
                        "repo": "org/desk",
                        "branch": "main",
                        "revision": 5,
                        "rounds": [{"round": 1, "generation": 1}],
                    })
                    .to_string();
                    let env = HistoryEnvelope {
                        payload,
                        signature: "fixture-sig".into(),
                    };
                    fs::write(&self.target, serde_json::to_vec(&env).unwrap()).unwrap();
                }
                let stdout =
                    json!({"t0":"pass","reports":[{"id":"smoke","stepsExecuted":2}]}).to_string();
                Ok(CommandOutput {
                    stdout,
                    stderr: String::new(),
                    exit_code: 0,
                    terminated_by_signal: None,
                })
            }
        }
        let mid_binding = h.managed(&m, 1, 1, &da, &db);
        let mid_path = PathBuf::from(mid_binding.history_path.as_deref().unwrap());
        let err = verify_with_managed(
            VerifyParams {
                root: &h.root,
                dir: &h.dir,
                args: [&h.base, "desk", "r", &a, &b],
                round: 1,
                managed: Some(&mid_binding),
                target_dir: Some(h.target_dir.clone()),
            },
            &mut MutatingRunner {
                target: mid_path,
                calls: &calls,
            },
            &|| verify_managed_history_file(&mid_binding, &h.root, "history_changed"),
        )
        .unwrap_err();
        assert_eq!(err, "history_changed");
        assert!(!path.exists());
    }

    #[test]
    fn managed_history_enforces_i3_and_i9_through_verify_with_managed() {
        let h = RepoHarness::new();
        let m1 = manifest(&h.root, &h.base, &h.head, 1).unwrap();
        let (a1, da1) = h.write_review("alpha1", "alpha", &m1, "approve");
        let (b1, db1) = h.write_review("beta1", "beta", &m1, "approve");
        let head = h.head.to_ascii_lowercase();
        let base = h.base.to_ascii_lowercase();
        let other_head = "c".repeat(40);
        let other_base = "d".repeat(40);

        let run_case = |round_manifest: &ReviewManifest,
                        left: &str,
                        right: &str,
                        dl: &str,
                        dr: &str,
                        rounds: Value,
                        name: &str| {
            let mut exec = h.managed(round_manifest, 1, 1, dl, dr);
            let (p, d) = h.write_history_payload(name, rounds, 4);
            exec.history_path = Some(p);
            exec.history_digest = d;
            let calls = Cell::new(0);
            let res = verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", left, right],
                    round: round_manifest.round,
                    managed: Some(&exec),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &calls,
                },
                &|| Ok(()),
            );
            (res, calls.get())
        };

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([
                h.history_round(1, 1),
                h.history_round(2, 1),
                h.history_round(3, 1),
                h.history_round(1, 1),
            ]),
            "history-4r.json",
        );
        assert_eq!(res.unwrap_err(), "round_state_invariant_violation");
        assert_eq!(calls, 0);

        let mut infra_exec = h.managed(&m1, 2, 1, &da1, &db1);
        let (p, d) = h.write_history_payload(
            "history-infra.json",
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "timeout"},
                            {"attempt": 2, "session": "alpha", "generation": 1, "started": 2, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "session": "beta", "generation": 1, "started": 1, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    }
                ]
            }]),
            4,
        );
        infra_exec.history_path = Some(p);
        infra_exec.history_digest = d;
        let infra_calls = Cell::new(0);
        assert!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a1, &b1],
                    round: 1,
                    managed: Some(&infra_exec),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &infra_calls,
                },
                &|| Ok(()),
            )
            .is_ok()
        );
        assert!(infra_calls.get() > 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "malformed_json"},
                            {"attempt": 2, "started": 2, "state": "failed", "reason": "head_mismatch"}
                        ]
                    },
                    {"slot": 1, "attempts": []}
                ]
            }]),
            "history-2-gate-rejects-incomplete.json",
        );
        assert_eq!(res.unwrap_err(), "managed_submission_mismatch");
        assert_eq!(calls, 0);

        let mut two_rejects_ok = h.managed(&m1, 2, 2, &da1, &db1);
        let (p, d) = h.write_history_payload(
            "history-2-gate-rejects-matched.json",
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "malformed_json"},
                            {"attempt": 2, "session": "alpha", "generation": 1, "started": 2, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "head_mismatch"},
                            {"attempt": 2, "session": "beta", "generation": 1, "started": 2, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    }
                ]
            }]),
            4,
        );
        two_rejects_ok.history_path = Some(p);
        two_rejects_ok.history_digest = d;
        let two_calls = Cell::new(0);
        assert!(
            verify_with_managed(
                VerifyParams {
                    root: &h.root,
                    dir: &h.dir,
                    args: [&h.base, "desk", "r", &a1, &b1],
                    round: 1,
                    managed: Some(&two_rejects_ok),
                    target_dir: Some(h.target_dir.clone()),
                },
                &mut Fixture {
                    mode: "success",
                    calls: &two_calls,
                },
                &|| Ok(()),
            )
            .is_ok()
        );
        assert!(two_calls.get() > 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "session": "alpha", "generation": 2, "started": 1, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "session": "beta", "generation": 1, "started": 1, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    }
                ]
            }]),
            "history-wrong-generation-approval.json",
        );
        assert_eq!(res.unwrap_err(), "managed_submission_mismatch");
        assert_eq!(calls, 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "legacyApproved": true,
                "reviewers": [
                    {"slot": 0, "attempts": []},
                    {"slot": 1, "attempts": []}
                ]
            }]),
            "history-legacy-approved.json",
        );
        assert!(res.is_ok());
        assert!(calls > 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "malformed_json"},
                            {"attempt": 2, "started": 2, "state": "failed", "reason": "head_mismatch"}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "started": 3, "state": "failed", "reason": "invalid_finding"}
                        ]
                    }
                ]
            }]),
            "history-3-gate-rejects.json",
        );
        assert_eq!(res.unwrap_err(), "round_state_invariant_violation");
        assert_eq!(calls, 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": true,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {"attempt": 1, "started": 1, "state": "failed", "reason": "malformed_json"},
                            {"attempt": 2, "started": 2, "state": "failed", "reason": "head_mismatch"}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "session": "old-b", "started": 3, "state": "responded", "head": head, "mergeBase": base, "verdict": "request_changes", "findings": []},
                            {"attempt": 2, "started": 4, "state": "failed", "reason": "invalid_verdict"}
                        ]
                    }
                ]
            }]),
            "history-rc-resets-reject.json",
        );
        assert_eq!(res.unwrap_err(), "review_requires_action");
        assert_eq!(calls, 0);

        let (res, calls) = run_case(
            &m1,
            &a1,
            &b1,
            &da1,
            &db1,
            json!([{
                "round": 1,
                "generation": 1,
                "head": head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "changesSeen": false,
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [
                            {
                                "attempt": 1,
                                "session": "prior-gen-a",
                                "started": 1,
                                "state": "responded",
                                "head": head,
                                "mergeBase": base,
                                "verdict": "approve",
                                "findings": [{
                                    "severity": "blocking",
                                    "path": "feature.rs",
                                    "line": 1,
                                    "message": "incorrect output"
                                }]
                            },
                            {"attempt": 2, "session": "alpha", "started": 3, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    },
                    {
                        "slot": 1,
                        "attempts": [
                            {"attempt": 1, "session": "beta", "started": 3, "state": "responded", "head": head, "mergeBase": base, "verdict": "approve", "findings": []}
                        ]
                    }
                ]
            }]),
            "history-aba-same-target.json",
        );
        assert_eq!(res.unwrap_err(), "review_requires_action");
        assert_eq!(calls, 0);

        let m2 = manifest(&h.root, &h.base, &h.head, 2).unwrap();
        let (a2, da2) = h.write_review("alpha2", "alpha", &m2, "approve");
        let (b2, db2) = h.write_review("beta2", "beta", &m2, "approve");
        let same_target_rounds = json!([
            {
                "round": 1,
                "generation": 1,
                "head": other_head,
                "mergeBase": base,
                "paths": ["feature.rs"],
                "reviewers": [
                    {
                        "slot": 0,
                        "attempts": [{
                            "attempt": 1,
                            "session": "r1-a",
                            "started": 1,
                            "state": "responded",
                            "head": head,
                            "mergeBase": base,
                            "verdict": "request_changes",
                            "findings": [{
                                "severity": "blocking",
                                "path": "feature.rs",
                                "line": 1,
                                "message": "incorrect output"
                            }]
                        }]
                    },
                    {"slot": 1, "attempts": []}
                ]
            },
            h.history_round(2, 1)
        ]);
        let (res, calls) = run_case(
            &m2,
            &a2,
            &b2,
            &da2,
            &db2,
            same_target_rounds.clone(),
            "history-attempt-head-aba.json",
        );
        assert_eq!(res.unwrap_err(), "review_requires_action");
        assert_eq!(calls, 0);

        let fid = compute_finding_id(&Finding {
            severity: Severity::Blocking,
            kind: FindingKind::Defect,
            lens: Lens::Bug,
            path: Some("feature.rs".into()),
            line: Some(1),
            side: Side::New,
            snippet: None,
            class: None,
            message: "incorrect output".into(),
        });
        let accepted_a_body = json!({
            "reviewer": {"provider": "alpha", "model": "alpha", "session": "alpha"},
            "head_sha": h.head,
            "manifest_sha256": m2.canonical_sha256(),
            "round": 2,
            "verdict": "approve",
            "coverage": [{"path": "feature.rs", "state": {"status": "reviewed"}}],
            "responses": [{
                "finding_id": fid,
                "accepted": true,
                "outcome": "intentional",
                "reason_sha256": "deadbeef"
            }],
        })
        .to_string();
        let a2_acc_path = h.dir.join("alpha2_acc");
        fs::write(&a2_acc_path, &accepted_a_body).unwrap();
        let a2_acc = a2_acc_path.to_str().unwrap().to_owned();
        let da2_acc = sha256_hex(accepted_a_body.as_bytes());
        let self_close_body = json!({
            "reviewer": {"provider": "beta", "model": "beta", "session": "beta"},
            "head_sha": h.head,
            "manifest_sha256": m2.canonical_sha256(),
            "round": 2,
            "verdict": "approve",
            "coverage": [{"path": "feature.rs", "state": {"status": "reviewed"}}],
            "responses": [{
                "finding_id": fid,
                "accepted": false,
                "outcome": "reviewer_wrong",
                "reason_sha256": "deadbeef"
            }],
        })
        .to_string();
        let b2_sc_path = h.dir.join("beta2_sc");
        fs::write(&b2_sc_path, &self_close_body).unwrap();
        let b2_sc = b2_sc_path.to_str().unwrap().to_owned();
        let db2_sc = sha256_hex(self_close_body.as_bytes());
        let (res, calls) = run_case(
            &m2,
            &a2_acc,
            &b2_sc,
            &da2_acc,
            &db2_sc,
            same_target_rounds,
            "history-self-close.json",
        );
        assert_eq!(res.unwrap_err(), "review_requires_action");
        assert_eq!(calls, 0);

        let (res, calls) = run_case(
            &m2,
            &a2,
            &b2,
            &da2,
            &db2,
            json!([
                {
                    "round": 1,
                    "generation": 1,
                    "head": head,
                    "mergeBase": other_base,
                    "paths": ["feature.rs"],
                    "reviewers": [
                        {
                            "slot": 0,
                            "attempts": [{
                                "attempt": 1,
                                "session": "r1-a",
                                "started": 1,
                                "state": "responded",
                                "head": head,
                                "mergeBase": other_base,
                                "verdict": "request_changes",
                                "findings": [{
                                    "severity": "blocking",
                                    "path": "feature.rs",
                                    "line": 1,
                                    "message": "incorrect output"
                                }]
                            }]
                        },
                        {"slot": 1, "attempts": []}
                    ]
                },
                h.history_round(2, 1)
            ]),
            "history-moved-merge-base.json",
        );
        assert!(res.is_ok());
        assert!(calls > 0);

        let invalid_cases = [
            (
                "missing-round",
                json!([
                    {"generation": 1, "head": head, "mergeBase": base, "reviewers": [{"slot": 0, "attempts": []}, {"slot": 1, "attempts": []}]},
                    h.history_round(1, 1)
                ]),
            ),
            (
                "missing-reviewers",
                json!([{"round": 1, "generation": 1, "head": head, "mergeBase": base}]),
            ),
            (
                "unknown-severity",
                json!([{"round": 1, "generation": 1, "head": head, "mergeBase": base, "reviewers": [{"slot": 0, "attempts": [{"state": "responded", "head": head, "mergeBase": base, "verdict": "request_changes", "findings": [{"severity": "critical", "path": "feature.rs", "line": 1, "message": "bad"}]}]}, {"slot": 1, "attempts": []}]}]),
            ),
            (
                "missing-message",
                json!([{"round": 1, "generation": 1, "head": head, "mergeBase": base, "reviewers": [{"slot": 0, "attempts": [{"state": "responded", "head": head, "mergeBase": base, "verdict": "request_changes", "findings": [{"severity": "blocking", "path": "feature.rs", "line": 1}]}]}, {"slot": 1, "attempts": []}]}]),
            ),
            (
                "unknown-state",
                json!([{"round": 1, "generation": 1, "head": head, "mergeBase": base, "reviewers": [{"slot": 0, "attempts": [{"state": "weird"}]}, {"slot": 1, "attempts": []}]}]),
            ),
            (
                "unknown-reason",
                json!([{"round": 1, "generation": 1, "head": head, "mergeBase": base, "reviewers": [{"slot": 0, "attempts": [{"state": "failed", "reason": "mystery"}]}, {"slot": 1, "attempts": []}]}]),
            ),
        ];
        for (label, bad_rounds) in invalid_cases {
            let (res, calls) = run_case(
                &m1,
                &a1,
                &b1,
                &da1,
                &db1,
                bad_rounds,
                &format!("history-bad-{label}.json"),
            );
            assert_eq!(res.unwrap_err(), "invalid_history", "{label}");
            assert_eq!(calls, 0, "{label}");
        }
    }
}
