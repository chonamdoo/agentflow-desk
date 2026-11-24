use std::collections::BTreeMap;
use std::fmt::Write as _;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{
    AbortCause, EdgeClass, GateOutcome, Payload, PrincipalKind, ReadCoverage, ReceiptRef,
    ReviewCoverageState, ReviewVerdict, VerifyResult,
};
use serde_json::{Map, Value, json};

use crate::control::StartRequested;
use crate::cost::{RunIndex, calls, snapshot};
use crate::store::RunDir;
use crate::{Outcome, line};

pub(crate) const USAGE: &str = "usage: af retro [--run <uuidv7>] [--json]\nRead-only ledger analysis and factory self-improvement recommendations.\n";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Opts {
    pub(crate) run: Option<String>,
    pub(crate) json: bool,
}

pub(crate) fn parse(args: &[&str]) -> Option<Opts> {
    let mut run = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if run.is_none() => {
                let val = *args.get(i + 1)?;
                if !crate::is_uuidv7(val) {
                    return None;
                }
                run = Some(val.to_owned());
                i += 2;
            }
            "--json" if !json_out => {
                json_out = true;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(Opts {
        run,
        json: json_out,
    })
}

#[derive(Default)]
struct RunSummary {
    run: String,
    composition: Option<String>,
    treatment_digest: Option<String>,
    host: String,
    provider: String,
    models_observed: Vec<String>,
    exec_args_digest: Option<String>,
    base_sha: String,
    af_build: String,
    af_build_fingerprint: Option<String>,
    status: &'static str,
    abort_cause: Option<&'static str>,
    summary_reused: bool,
    worker_claims: u64,
    independent_verify_green: bool,
    independent_review_approve: bool,
    rework_edges: u64,
    decisions_opened: u64,
    decisions_answered: u64,
    human_aborted: bool,
    verify_total: u64,
    verify_failed: u64,
    verify_error: u64,
    verify_unavailable: u64,
    verify_incomplete: u64,
    verify_invalid: u64,
    verify_flaky: u64,
    max_same_gate_failures: u64,
    review_request_changes: u64,
    rework_renders: u64,
    calls: u64,
    observed_calls: u64,
    known_usd: f64,
    usd_missing: u64,
    runs_without_cost: bool,
    effort_drift_calls: u64,
    model_drift_calls: u64,
    model_missing: u64,
    worker_reviewer_same_model: u64,
    skill_reads: u64,
    duplicate_skill_reads: u64,
    budget_over_renders: u64,
}

struct NoGenesisStart {
    request_id: String,
    run: String,
    origin: String,
    cancelled: bool,
}

struct UnreadableRun {
    run: String,
    reason: String,
}

#[derive(Default)]
struct RetroMetrics {
    done: u64,
    aborted: u64,
    aborted_by_cause: BTreeMap<&'static str, u64>,
    active: u64,
    unreadable: u64,
    unreadable_entries: Vec<UnreadableRun>,
    no_genesis_starts: Vec<NoGenesisStart>,
    blocked_events: u64,
    task_failures: u64,
    provider_errors: u64,
    verify_total: u64,
    verify_green: u64,
    verify_failed: u64,
    verify_error: u64,
    verify_unavailable: u64,
    verify_incomplete: u64,
    verify_invalid: u64,
    verify_flaky: u64,
    contract_broken: u64,
    test_first: u64,
    failing_gates: Vec<(String, u64)>,
    thrashing_gates: Vec<(String, u64)>,
    retry_thrash_runs: u64,
    max_same_gate_failures_per_run: u64,
    max_verify_failed_per_run: u64,
    calls: u64,
    observed_calls: u64,
    known_usd: f64,
    usd_missing: u64,
    runs_without_cost: u64,
    effort_drift_calls: u64,
    effort_unknown_calls: u64,
    model_drift_calls: u64,
    model_missing: u64,
    worker_reviewer_same_model_runs: u64,
    same_model_pairs: Vec<((String, String), u64)>,
    review_total: u64,
    review_approve: u64,
    review_request_changes: u64,
    review_unavailable: u64,
    rework_renders: u64,
    max_rework_renders_per_run: u64,
    ungrounded_findings: u64,
    partial_or_failed_coverage: u64,
    review_limit_reached: u64,
    max_request_changes_per_run: u64,
    renders: u64,
    budget_over_renders: u64,
    truncated_renders: u64,
    total_render_bytes: u64,
    total_skill_bytes: u64,
    skipped_skill_events: u64,
    skill_reads: u64,
    full_reads: u64,
    partial_reads: u64,
    duplicate_reads: u64,
    max_duplicate_reads_per_run: u64,
    has_partial_heavy_run: bool,
    read_files: Vec<((String, String), u64)>,
    runs: Vec<RunSummary>,
}

type SkillReadDupKey = (
    Option<u64>,
    String,
    String,
    String,
    Option<u64>,
    Option<u64>,
);

fn bump_count<K: PartialEq>(counts: &mut Vec<(K, u64)>, key: K) -> u64 {
    if let Some((_, n)) = counts.iter_mut().find(|(k, _)| *k == key) {
        *n = n.saturating_add(1);
        return *n;
    }
    counts.push((key, 1));
    1
}

struct Recommendation {
    code: &'static str,
    severity: &'static str,
    category: &'static str,
    evidence: String,
    action: &'static str,
}

const MAX_RECEIPT_BYTES: u64 = 4 * 1024 * 1024;

fn model_provider_key(model_observed: &str) -> (String, String) {
    let trimmed = model_observed.trim();
    if let Some((prefix, rest)) = trimmed.split_once('/')
        && !prefix.is_empty()
        && !rest.is_empty()
    {
        return (prefix.to_ascii_lowercase(), rest.to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    let provider = if lower.starts_with("claude") {
        "claude"
    } else if lower.starts_with("codex")
        || lower.starts_with("gpt-")
        || lower == "o1"
        || lower.starts_with("o1-")
        || lower == "o3"
        || lower.starts_with("o3-")
        || lower == "o4"
        || lower.starts_with("o4-")
    {
        "codex"
    } else if lower.starts_with("gemini") {
        "gemini"
    } else {
        "unknown"
    };
    (provider.to_owned(), trimmed.to_owned())
}

fn read_pinned_receipt(dir: &RunDir, seq: u64, expected: &ReceiptRef) -> Option<Vec<u8>> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, openat};
    use std::io::Read as _;

    if expected.bytes > MAX_RECEIPT_BYTES {
        return None;
    }
    let verify_fd = openat(
        dir.directory_fd(),
        "verify",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let fd = openat(
        &verify_fd,
        format!("{seq}.json"),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let st = fstat(&fd).ok()?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return None;
    }
    let st_size = u64::try_from(st.st_size).ok()?;
    if st_size != expected.bytes {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(expected.bytes).ok()?);
    std::fs::File::from(fd)
        .take(MAX_RECEIPT_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 != expected.bytes || sha256_hex(&bytes) != expected.sha256 {
        return None;
    }
    Some(bytes)
}

fn receipt_failed_gates(dir: &RunDir, seq: u64, expected: Option<&ReceiptRef>) -> Vec<String> {
    let Some(receipt_ref) = expected else {
        return Vec::new();
    };
    let Some(bytes) = read_pinned_receipt(dir, seq, receipt_ref) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut gates = Vec::new();
    for g in val["gates"].as_array().into_iter().flatten() {
        if g["outcome"].as_str() == Some("fail")
            && g["required"].as_bool() == Some(true)
            && g["mode"].as_str() != Some("observe")
            && let Some(id) = g["id"].as_str().map(str::trim).filter(|s| !s.is_empty())
            && !gates.iter().any(|seen| seen == id)
        {
            gates.push(id.to_owned());
        }
    }
    gates
}

#[cfg(test)]
fn analyze_run(
    metrics: &mut RetroMetrics,
    run_id: &str,
    records: &[Record],
    run_dir: Option<&RunDir>,
) -> Result<(), (String, u8)> {
    analyze_run_with_request(metrics, run_id, records, run_dir, None)
}

fn analyze_run_with_request(
    metrics: &mut RetroMetrics,
    run_id: &str,
    records: &[Record],
    run_dir: Option<&RunDir>,
    start_req: Option<&StartRequested>,
) -> Result<(), (String, u8)> {
    let cost_rows = calls(run_id, records)?;
    let mut run_known_usd_check = metrics.known_usd;
    for row in &cost_rows {
        if let Some(usd) = row["usd"].as_f64() {
            run_known_usd_check += usd;
        }
    }
    if !run_known_usd_check.is_finite() {
        return Err(("retro cost USD total overflow".to_owned(), 2));
    }
    let mut per_run = RunSummary {
        run: run_id.to_owned(),
        host: start_req
            .and_then(|r| r.host.clone())
            .unwrap_or_else(|| "unknown".to_owned()),
        provider: start_req
            .and_then(|r| r.provider.clone())
            .unwrap_or_else(|| "unknown".to_owned()),
        exec_args_digest: start_req
            .and_then(|r| r.exec_args.as_ref())
            .filter(|args| !args.is_empty())
            .map(|args| sha256_hex(&af_core::ledger::canonical(&json!(args)))),
        base_sha: "unknown".to_owned(),
        af_build: "unknown".to_owned(),
        status: "active",
        ..RunSummary::default()
    };
    let mut run_skill_reads: Vec<(SkillReadDupKey, u64)> = Vec::new();
    let mut run_gate_failures: Vec<(String, u64)> = Vec::new();
    let mut run_full_reads = 0u64;
    let mut run_partial_reads = 0u64;

    for record in records {
        match &record.payload {
            Payload::RunCreated(rc) => {
                if !rc.host_compat.host.trim().is_empty() {
                    per_run.host = rc.host_compat.host.clone();
                }
                if !rc.integration_base_oid.trim().is_empty() {
                    per_run.base_sha = rc.integration_base_oid.clone();
                }
                if !rc.kit_version.trim().is_empty() {
                    per_run.af_build = rc.kit_version.clone();
                }
                per_run.af_build_fingerprint =
                    Some(sha256_hex(&af_core::ledger::canonical(&json!([
                        rc.kit_version,
                        rc.render_format,
                        rc.prompt_protocol_digest,
                        rc.pricing_digest,
                        rc.security_digest
                    ]))));
            }
            Payload::BundlePinned(b) => {
                per_run.composition = Some(format!("{}@{}", b.graph.id, b.graph.version));
                per_run.treatment_digest = Some(b.graph.treatment_digest.clone());
            }
            Payload::RunDone(_) => per_run.status = "done",
            Payload::RunAborted(a) => {
                per_run.status = "aborted";
                per_run.abort_cause = Some(match a.cause {
                    Some(AbortCause::User) => "user",
                    Some(AbortCause::Hold) => "hold",
                    None => "unknown",
                });
                per_run.human_aborted = a.authorized_by.kind == PrincipalKind::Human;
            }
            Payload::DecisionOpened(_) => {
                per_run.decisions_opened = per_run.decisions_opened.saturating_add(1);
            }
            Payload::ApprovalUserDecision(_) => {
                per_run.decisions_answered = per_run.decisions_answered.saturating_add(1);
            }
            Payload::EdgeTaken(e) if e.class == EdgeClass::Rework => {
                per_run.rework_edges = per_run.rework_edges.saturating_add(1);
            }
            Payload::HandoffWritten(h) if h.valid => {
                per_run.worker_claims = per_run.worker_claims.saturating_add(1);
            }
            Payload::RunBlocked(_) => {
                metrics.blocked_events = metrics.blocked_events.saturating_add(1);
            }
            Payload::TaskFailed(_) => {
                metrics.task_failures = metrics.task_failures.saturating_add(1);
            }
            Payload::ProviderError(e) if e.provider_reported() => {
                metrics.provider_errors = metrics.provider_errors.saturating_add(1);
            }
            Payload::EvidenceVerify(v) => {
                metrics.verify_total = metrics.verify_total.saturating_add(1);
                per_run.verify_total = per_run.verify_total.saturating_add(1);
                let any_flaky = v.flaky || v.observed.iter().any(|g| g.flaky == Some(true));
                if any_flaky {
                    metrics.verify_flaky = metrics.verify_flaky.saturating_add(1);
                    per_run.verify_flaky = per_run.verify_flaky.saturating_add(1);
                }
                match v.result {
                    VerifyResult::Green => {
                        metrics.verify_green = metrics.verify_green.saturating_add(1);
                        per_run.independent_verify_green = true;
                    }
                    VerifyResult::Fail => {
                        metrics.verify_failed = metrics.verify_failed.saturating_add(1);
                        per_run.verify_failed = per_run.verify_failed.saturating_add(1);
                        if v.rerun_seq.is_none() {
                            let required_gates = run_dir
                                .map(|dir| {
                                    receipt_failed_gates(dir, record.seq, v.receipt.as_ref())
                                })
                                .unwrap_or_default();
                            let mut failing_gates = required_gates.clone();
                            for g in &v.observed {
                                if g.outcome == GateOutcome::Fail
                                    && !failing_gates.iter().any(|seen| seen == &g.gate)
                                {
                                    failing_gates.push(g.gate.clone());
                                }
                            }
                            if failing_gates.is_empty() {
                                let fallback = v.stack_id.as_deref().unwrap_or("verify").to_owned();
                                bump_count(&mut metrics.failing_gates, fallback);
                            } else {
                                for gate in failing_gates {
                                    bump_count(&mut metrics.failing_gates, gate);
                                }
                            }
                            for gate in required_gates {
                                bump_count(&mut run_gate_failures, gate);
                            }
                        }
                    }
                    VerifyResult::Error => {
                        metrics.verify_error = metrics.verify_error.saturating_add(1);
                        per_run.verify_error = per_run.verify_error.saturating_add(1);
                    }
                    VerifyResult::Unavailable => {
                        metrics.verify_unavailable = metrics.verify_unavailable.saturating_add(1);
                        per_run.verify_unavailable = per_run.verify_unavailable.saturating_add(1);
                    }
                    VerifyResult::Incomplete => {
                        metrics.verify_incomplete = metrics.verify_incomplete.saturating_add(1);
                        per_run.verify_incomplete = per_run.verify_incomplete.saturating_add(1);
                    }
                    VerifyResult::Invalid => {
                        metrics.verify_invalid = metrics.verify_invalid.saturating_add(1);
                        per_run.verify_invalid = per_run.verify_invalid.saturating_add(1);
                    }
                }
            }
            Payload::EvidenceTestFirst(_) => {
                metrics.test_first = metrics.test_first.saturating_add(1);
            }
            Payload::EvidenceContract(c) if !c.broken.is_empty() || c.cases_lost > 0 => {
                metrics.contract_broken = metrics.contract_broken.saturating_add(1);
            }
            Payload::EvidenceReview(rev) => {
                metrics.review_total = metrics.review_total.saturating_add(1);
                match rev.verdict {
                    ReviewVerdict::Approve => {
                        metrics.review_approve = metrics.review_approve.saturating_add(1);
                        per_run.independent_review_approve = true;
                    }
                    ReviewVerdict::RequestChanges => {
                        metrics.review_request_changes =
                            metrics.review_request_changes.saturating_add(1);
                        per_run.review_request_changes =
                            per_run.review_request_changes.saturating_add(1);
                    }
                    ReviewVerdict::Unavailable => {
                        metrics.review_unavailable = metrics.review_unavailable.saturating_add(1);
                    }
                }
                if let Some(g) = &rev.grounding {
                    metrics.ungrounded_findings = metrics
                        .ungrounded_findings
                        .saturating_add(g.findings_ungrounded);
                }
                if let Some(cov) = &rev.coverage
                    && cov.terminal_state != ReviewCoverageState::Complete
                {
                    metrics.partial_or_failed_coverage =
                        metrics.partial_or_failed_coverage.saturating_add(1);
                }
                if rev.review_limit_reached {
                    metrics.review_limit_reached = metrics.review_limit_reached.saturating_add(1);
                }
            }
            Payload::RenderEmitted(r) => {
                metrics.renders = metrics.renders.saturating_add(1);
                metrics.total_render_bytes = metrics
                    .total_render_bytes
                    .saturating_add(r.prefix_bytes.saturating_add(r.suffix_bytes));
                for skill in &r.skills {
                    metrics.total_skill_bytes =
                        metrics.total_skill_bytes.saturating_add(skill.bytes);
                }
                metrics.skipped_skill_events = metrics
                    .skipped_skill_events
                    .saturating_add(r.skipped_skills.len() as u64);
                if r.budget.over {
                    metrics.budget_over_renders = metrics.budget_over_renders.saturating_add(1);
                    per_run.budget_over_renders = per_run.budget_over_renders.saturating_add(1);
                }
                if !r.truncated.is_empty() {
                    metrics.truncated_renders = metrics.truncated_renders.saturating_add(1);
                }
                if let Some(rr) = &r.rework_reasons
                    && (!rr.reviews.is_empty() || !rr.verify.is_empty())
                {
                    metrics.rework_renders = metrics.rework_renders.saturating_add(1);
                    per_run.rework_renders = per_run.rework_renders.saturating_add(1);
                }
            }
            Payload::SkillRead(sr) => {
                metrics.skill_reads = metrics.skill_reads.saturating_add(1);
                per_run.skill_reads = per_run.skill_reads.saturating_add(1);
                match sr.coverage {
                    ReadCoverage::Full => {
                        metrics.full_reads = metrics.full_reads.saturating_add(1);
                        run_full_reads = run_full_reads.saturating_add(1);
                    }
                    ReadCoverage::Partial => {
                        metrics.partial_reads = metrics.partial_reads.saturating_add(1);
                        run_partial_reads = run_partial_reads.saturating_add(1);
                    }
                }
                bump_count(&mut metrics.read_files, (sr.skill.clone(), sr.file.clone()));
                let dup_key = (
                    sr.attempt,
                    sr.skill.clone(),
                    sr.file.clone(),
                    sr.sha256.clone(),
                    sr.offset,
                    sr.limit,
                );
                if bump_count(&mut run_skill_reads, dup_key) > 1 {
                    metrics.duplicate_reads = metrics.duplicate_reads.saturating_add(1);
                    per_run.duplicate_skill_reads = per_run.duplicate_skill_reads.saturating_add(1);
                }
            }
            _ => {}
        }
    }

    let mut run_worker_models: Vec<(String, String)> = Vec::new();
    let mut run_reviewer_models: Vec<(String, String)> = Vec::new();
    if cost_rows.is_empty() {
        metrics.usd_missing = metrics.usd_missing.saturating_add(1);
        per_run.usd_missing = per_run.usd_missing.saturating_add(1);
        metrics.runs_without_cost = metrics.runs_without_cost.saturating_add(1);
        per_run.runs_without_cost = true;
    }
    for row in &cost_rows {
        metrics.calls = metrics.calls.saturating_add(1);
        per_run.calls = per_run.calls.saturating_add(1);
        if let Some(usd) = row["usd"].as_f64() {
            metrics.observed_calls = metrics.observed_calls.saturating_add(1);
            per_run.observed_calls = per_run.observed_calls.saturating_add(1);
            metrics.known_usd += usd;
            per_run.known_usd += usd;
        } else {
            metrics.usd_missing = metrics.usd_missing.saturating_add(1);
            per_run.usd_missing = per_run.usd_missing.saturating_add(1);
        }
        if row["effort_drift"].as_bool() == Some(true) {
            metrics.effort_drift_calls = metrics.effort_drift_calls.saturating_add(1);
            per_run.effort_drift_calls = per_run.effort_drift_calls.saturating_add(1);
        } else if !row["effort"].is_null() && row["effort_observed"].is_null() {
            metrics.effort_unknown_calls = metrics.effort_unknown_calls.saturating_add(1);
        }
        let model_observed = row["model_observed"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(obs) = model_observed {
            if let Some(req) = row["model_requested"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && req != obs
            {
                metrics.model_drift_calls = metrics.model_drift_calls.saturating_add(1);
                per_run.model_drift_calls = per_run.model_drift_calls.saturating_add(1);
            }
            let key = model_provider_key(obs);
            if !per_run.models_observed.iter().any(|m| m == obs) {
                per_run.models_observed.push(obs.to_owned());
            }
            if per_run.provider == "unknown" && key.0 != "unknown" {
                per_run.provider = key.0.clone();
            }
            match row["kind"].as_str() {
                Some("worker" | "host") if !run_worker_models.contains(&key) => {
                    run_worker_models.push(key);
                }
                Some("reviewer") if !run_reviewer_models.contains(&key) => {
                    run_reviewer_models.push(key);
                }
                _ => {}
            }
        } else {
            metrics.model_missing = metrics.model_missing.saturating_add(1);
            per_run.model_missing = per_run.model_missing.saturating_add(1);
        }
    }
    if per_run.models_observed.is_empty() {
        per_run.models_observed.push("unknown".to_owned());
    } else {
        af_core::sort::ord(&mut per_run.models_observed);
    }
    if let Some(summary_card) = crate::summary::card_with_dir(run_id, records, run_dir) {
        per_run.summary_reused = true;
        if let Some(rework_n) = summary_card
            .get("summary")
            .and_then(|s| s.get("rounds"))
            .and_then(|r| r.get("rework"))
            .and_then(Value::as_u64)
        {
            per_run.rework_edges = per_run.rework_edges.max(rework_n);
        }
    }
    if !metrics.known_usd.is_finite() {
        return Err(("retro cost USD total overflow".to_owned(), 2));
    }

    let mut run_max_gate_failures = 0u64;
    let mut run_had_thrash = false;
    for (gate, count) in &run_gate_failures {
        run_max_gate_failures = run_max_gate_failures.max(*count);
        if *count >= 3 {
            run_had_thrash = true;
            if let Some((_, existing)) = metrics.thrashing_gates.iter_mut().find(|(g, _)| g == gate)
            {
                *existing = (*existing).max(*count);
            } else {
                metrics.thrashing_gates.push((gate.clone(), *count));
            }
        }
    }
    per_run.max_same_gate_failures = run_max_gate_failures;
    metrics.max_same_gate_failures_per_run = metrics
        .max_same_gate_failures_per_run
        .max(run_max_gate_failures);
    if run_had_thrash {
        metrics.retry_thrash_runs = metrics.retry_thrash_runs.saturating_add(1);
    }

    let mut run_same_model = 0u64;
    for pair in &run_worker_models {
        if run_reviewer_models.contains(pair) {
            run_same_model = run_same_model.saturating_add(1);
            bump_count(&mut metrics.same_model_pairs, pair.clone());
        }
    }
    if run_same_model > 0 {
        per_run.worker_reviewer_same_model = run_same_model;
        metrics.worker_reviewer_same_model_runs =
            metrics.worker_reviewer_same_model_runs.saturating_add(1);
    }

    match per_run.status {
        "done" => metrics.done = metrics.done.saturating_add(1),
        "aborted" => {
            metrics.aborted = metrics.aborted.saturating_add(1);
            let cause = per_run.abort_cause.unwrap_or("unknown");
            let entry = metrics.aborted_by_cause.entry(cause).or_insert(0);
            *entry = entry.saturating_add(1);
        }
        _ => metrics.active = metrics.active.saturating_add(1),
    }
    metrics.max_verify_failed_per_run =
        metrics.max_verify_failed_per_run.max(per_run.verify_failed);
    metrics.max_request_changes_per_run = metrics
        .max_request_changes_per_run
        .max(per_run.review_request_changes);
    metrics.max_rework_renders_per_run = metrics
        .max_rework_renders_per_run
        .max(per_run.rework_renders);
    metrics.max_duplicate_reads_per_run = metrics
        .max_duplicate_reads_per_run
        .max(per_run.duplicate_skill_reads);
    if run_partial_reads > run_full_reads && run_partial_reads >= 3 {
        metrics.has_partial_heavy_run = true;
    }
    metrics.runs.push(per_run);
    Ok(())
}

fn ranked_counts<K: Clone + Ord>(counts: &[(K, u64)], limit: usize) -> Vec<(K, u64)> {
    let mut ranked = counts.to_vec();
    af_core::sort::by(&mut ranked, &mut |a, b| {
        b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0))
    });
    ranked.truncate(limit);
    ranked
}

fn recommendations(metrics: &RetroMetrics) -> Vec<Recommendation> {
    let mut out = Vec::new();
    let gates = ranked_counts(&metrics.failing_gates, 3);
    if metrics.max_verify_failed_per_run >= 2 || gates.first().is_some_and(|(_, c)| *c >= 2) {
        let top = gates
            .iter()
            .map(|(g, c)| format!("{g} ({c})"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Recommendation {
            code: "repeated_verify_failures",
            severity: "high",
            category: "verify",
            evidence: format!(
                "{} failed verify runs across {} total (max {}/run; top gates: {})",
                metrics.verify_failed,
                metrics.verify_total,
                metrics.max_verify_failed_per_run,
                if top.is_empty() { "none".to_owned() } else { top }
            ),
            action: "Isolate the failing verify gate, add a fast targeted pre-check, or capture the fix pattern into a reusable skill runbook.",
        });
    }
    if metrics.retry_thrash_runs > 0 {
        let top = ranked_counts(&metrics.thrashing_gates, 3)
            .into_iter()
            .map(|(g, c)| format!("{g} ({c}x/run)"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Recommendation {
            code: "retry_thrash_detected",
            severity: "high",
            category: "verify",
            evidence: format!(
                "{} run(s) hit >= 3 failed verify attempts on the same gate (max {}/run; gates: {})",
                metrics.retry_thrash_runs, metrics.max_same_gate_failures_per_run, top
            ),
            action: "Halt or escalate after 3 failed attempts on the same gate with raw gate output rather than continuing blind retries.",
        });
    }
    if metrics.verify_flaky > 0 {
        out.push(Recommendation {
            code: "flaky_verify_gates",
            severity: "high",
            category: "verify",
            evidence: format!("{} flaky verify observations recorded", metrics.verify_flaky),
            action: "Stabilize or quarantine flaky test targets so verify retries do not burn rework rounds.",
        });
    }
    if metrics.contract_broken > 0 {
        out.push(Recommendation {
            code: "contract_regressions",
            severity: "high",
            category: "verify",
            evidence: format!(
                "{} broken contract probes recorded",
                metrics.contract_broken
            ),
            action: "Tighten task write scopes or run contract checks earlier before integration.",
        });
    }
    if metrics.effort_drift_calls > 0 {
        out.push(Recommendation {
            code: "effort_drift_detected",
            severity: "medium",
            category: "cost",
            evidence: format!(
                "{} of {} cost.call records drifted between requested and observed effort",
                metrics.effort_drift_calls, metrics.calls
            ),
            action: "Align provider launch flags and profile effort settings so observed effort matches requested effort.",
        });
    }
    if metrics.model_drift_calls > 0 {
        out.push(Recommendation {
            code: "model_drift_detected",
            severity: "medium",
            category: "cost",
            evidence: format!(
                "{} of {} cost.call records drifted between requested and observed model",
                metrics.model_drift_calls, metrics.calls
            ),
            action: "Check provider model aliases, fallbacks, and profile model pins so observed models match requested models.",
        });
    }
    if metrics.model_missing > 0 {
        out.push(Recommendation {
            code: "missing_model_observations",
            severity: "medium",
            category: "cost",
            evidence: format!(
                "{} of {} cost.call records are missing observed model telemetry",
                metrics.model_missing, metrics.calls
            ),
            action: "Ensure provider adapters capture observed model identifiers so cross-run model comparisons remain attributable.",
        });
    }
    if metrics.usd_missing > 0 {
        out.push(Recommendation {
            code: "missing_cost_observations",
            severity: "medium",
            category: "cost",
            evidence: format!(
                "{} missing USD observation(s) across {} cost.call record(s) ({} run(s) without cost.call)",
                metrics.usd_missing, metrics.calls, metrics.runs_without_cost
            ),
            action: "Verify transcript usage collection and pricing metadata so budget gates observe complete USD spend.",
        });
    }
    if metrics.max_request_changes_per_run >= 2 || metrics.max_rework_renders_per_run >= 2 {
        out.push(Recommendation {
            code: "high_review_rework",
            severity: "medium",
            category: "review",
            evidence: format!(
                "{} request-changes verdicts (max {}/run) and {} rework renders (max {}/run)",
                metrics.review_request_changes,
                metrics.max_request_changes_per_run,
                metrics.rework_renders,
                metrics.max_rework_renders_per_run
            ),
            action: "Promote recurring review findings into deterministic lint gates, repo review rules, or scoped worker skills.",
        });
    }
    if metrics.review_unavailable > 0
        || metrics.partial_or_failed_coverage > 0
        || metrics.ungrounded_findings > 0
    {
        out.push(Recommendation {
            code: "review_quality_gaps",
            severity: "medium",
            category: "review",
            evidence: format!(
                "unavailable: {}, partial/failed coverage: {}, ungrounded findings: {}",
                metrics.review_unavailable,
                metrics.partial_or_failed_coverage,
                metrics.ungrounded_findings
            ),
            action: "Tighten review diff chunking/angles and inspect reviewer provider health to keep coverage complete and grounded.",
        });
    }
    if metrics.worker_reviewer_same_model_runs > 0 {
        let top = ranked_counts(&metrics.same_model_pairs, 3)
            .into_iter()
            .map(|((p, m), c)| format!("{p}/{m} ({c})"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(Recommendation {
            code: "worker_reviewer_same_model",
            severity: "medium",
            category: "review",
            evidence: format!(
                "{} run(s) shared identical (provider, model) between worker and reviewer ({top})",
                metrics.worker_reviewer_same_model_runs
            ),
            action: "Configure distinct reviewer providers or models from the worker model to reduce self-enhancement review bias.",
        });
    }
    if metrics.budget_over_renders > 0 || metrics.truncated_renders > 0 {
        out.push(Recommendation {
            code: "skill_budget_or_truncation",
            severity: "medium",
            category: "skills",
            evidence: format!(
                "{} over-budget renders and {} truncated renders across {} total",
                metrics.budget_over_renders, metrics.truncated_renders, metrics.renders
            ),
            action: "Convert oversized inline skills to index form or narrow applicability with skip_when guards.",
        });
    }
    if metrics.max_duplicate_reads_per_run >= 2 || metrics.has_partial_heavy_run {
        let top = ranked_counts(&metrics.read_files, 1)
            .into_iter()
            .next()
            .map(|((s, f), n)| format!("{s}/{f} ({n}x)"))
            .unwrap_or_else(|| "none".to_owned());
        out.push(Recommendation {
            code: "repeated_skill_read_overhead",
            severity: "low",
            category: "skills",
            evidence: format!(
                "{} duplicate reads (max {}/run), {} partial vs {} full reads (top: {top})",
                metrics.duplicate_reads,
                metrics.max_duplicate_reads_per_run,
                metrics.partial_reads,
                metrics.full_reads
            ),
            action: "Trim or split frequently re-read skill companions so workers can absorb them in a single full read.",
        });
    }
    if metrics.provider_errors > 0 || metrics.task_failures > 0 {
        out.push(Recommendation {
            code: "provider_or_task_failures",
            severity: "medium",
            category: "reliability",
            evidence: format!(
                "{} provider errors and {} task failures recorded",
                metrics.provider_errors, metrics.task_failures
            ),
            action: "Review provider rate limits/retries and break failing tasks into smaller bounded steps.",
        });
    }
    out
}

fn ratio_value(numerator: u64, denominator: u64) -> Value {
    if denominator == 0 {
        Value::Null
    } else {
        json!(numerator as f64 / denominator as f64)
    }
}

#[derive(Default)]
struct CohortAcc {
    done: u64,
    aborted: u64,
    aborted_by_cause: BTreeMap<&'static str, u64>,
    active: u64,
    summary_reused: u64,
    rework_runs: u64,
    rework_renders: u64,
    rework_edges: u64,
    human_intervention_runs: u64,
    decisions_opened: u64,
    decisions_answered: u64,
    human_aborts: u64,
    worker_claim_runs: u64,
    independent_verify_green_runs: u64,
    independent_review_approve_runs: u64,
    calls: u64,
    observed_calls: u64,
    known_usd: f64,
    usd_missing: u64,
    runs_without_cost: u64,
}

type CohortKey = (
    String,
    String,
    String,
    Vec<String>,
    Option<String>,
    String,
    String,
    Option<String>,
);

fn build_observations(metrics: &RetroMetrics) -> Value {
    let confirmed_started = metrics
        .done
        .saturating_add(metrics.aborted)
        .saturating_add(metrics.active);
    let mut cohorts: BTreeMap<CohortKey, CohortAcc> = BTreeMap::new();
    let mut rework_runs = 0u64;
    let mut total_rework_edges = 0u64;
    let mut human_intervention_runs = 0u64;
    let mut decisions_opened = 0u64;
    let mut decisions_answered = 0u64;
    let mut human_aborts = 0u64;
    let mut worker_claim_runs = 0u64;
    let mut independent_verify_green_runs = 0u64;
    let mut independent_review_approve_runs = 0u64;

    for r in &metrics.runs {
        let has_rework = r.rework_renders > 0 || r.rework_edges > 0;
        let has_human = r.decisions_opened > 0 || r.decisions_answered > 0 || r.human_aborted;
        if has_rework {
            rework_runs = rework_runs.saturating_add(1);
        }
        total_rework_edges = total_rework_edges.saturating_add(r.rework_edges);
        if has_human {
            human_intervention_runs = human_intervention_runs.saturating_add(1);
        }
        decisions_opened = decisions_opened.saturating_add(r.decisions_opened);
        decisions_answered = decisions_answered.saturating_add(r.decisions_answered);
        if r.human_aborted {
            human_aborts = human_aborts.saturating_add(1);
        }
        if r.worker_claims > 0 {
            worker_claim_runs = worker_claim_runs.saturating_add(1);
        }
        if r.independent_verify_green {
            independent_verify_green_runs = independent_verify_green_runs.saturating_add(1);
        }
        if r.independent_review_approve {
            independent_review_approve_runs = independent_review_approve_runs.saturating_add(1);
        }
        let key: CohortKey = (
            r.treatment_digest
                .clone()
                .unwrap_or_else(|| "unknown".to_owned()),
            r.host.clone(),
            r.provider.clone(),
            r.models_observed.clone(),
            r.exec_args_digest.clone(),
            r.base_sha.clone(),
            r.af_build.clone(),
            r.af_build_fingerprint.clone(),
        );
        let acc = cohorts.entry(key).or_default();
        match r.status {
            "done" => acc.done = acc.done.saturating_add(1),
            "aborted" => {
                acc.aborted = acc.aborted.saturating_add(1);
                let cause = r.abort_cause.unwrap_or("unknown");
                let entry = acc.aborted_by_cause.entry(cause).or_insert(0);
                *entry = entry.saturating_add(1);
            }
            _ => acc.active = acc.active.saturating_add(1),
        }
        if r.summary_reused {
            acc.summary_reused = acc.summary_reused.saturating_add(1);
        }
        if has_rework {
            acc.rework_runs = acc.rework_runs.saturating_add(1);
        }
        acc.rework_renders = acc.rework_renders.saturating_add(r.rework_renders);
        acc.rework_edges = acc.rework_edges.saturating_add(r.rework_edges);
        if has_human {
            acc.human_intervention_runs = acc.human_intervention_runs.saturating_add(1);
        }
        acc.decisions_opened = acc.decisions_opened.saturating_add(r.decisions_opened);
        acc.decisions_answered = acc.decisions_answered.saturating_add(r.decisions_answered);
        if r.human_aborted {
            acc.human_aborts = acc.human_aborts.saturating_add(1);
        }
        if r.worker_claims > 0 {
            acc.worker_claim_runs = acc.worker_claim_runs.saturating_add(1);
        }
        if r.independent_verify_green {
            acc.independent_verify_green_runs = acc.independent_verify_green_runs.saturating_add(1);
        }
        if r.independent_review_approve {
            acc.independent_review_approve_runs =
                acc.independent_review_approve_runs.saturating_add(1);
        }
        acc.calls = acc.calls.saturating_add(r.calls);
        acc.observed_calls = acc.observed_calls.saturating_add(r.observed_calls);
        acc.known_usd += r.known_usd;
        acc.usd_missing = acc.usd_missing.saturating_add(r.usd_missing);
        if r.runs_without_cost {
            acc.runs_without_cost = acc.runs_without_cost.saturating_add(1);
        }
    }

    let cohort_rows: Vec<Value> = cohorts
        .into_iter()
        .map(
            |(
                (
                    treatment_digest,
                    host,
                    provider,
                    models_observed,
                    exec_args_digest,
                    base_sha,
                    af_build,
                    af_build_fingerprint,
                ),
                acc,
            )| {
                let started = acc
                    .done
                    .saturating_add(acc.aborted)
                    .saturating_add(acc.active);
                let cohort_usd = if acc.usd_missing == 0 {
                    json!(acc.known_usd)
                } else {
                    Value::Null
                };
                json!({
                    "treatment_digest": treatment_digest,
                    "environment": {
                        "host": host,
                        "provider": provider,
                        "models_observed": models_observed,
                        "exec_args_digest": exec_args_digest,
                        "base_sha": base_sha,
                        "af_build": af_build,
                        "af_build_fingerprint": af_build_fingerprint,
                    },
                    "runs_started": started,
                    "done": acc.done,
                    "aborted": acc.aborted,
                    "aborted_by_cause": acc.aborted_by_cause,
                    "active": acc.active,
                    "summary_cards_reused": acc.summary_reused,
                    "completion": {
                        "numerator": acc.done,
                        "denominator": started,
                        "missing": 0,
                        "rate": ratio_value(acc.done, started),
                    },
                    "rework": {
                        "numerator": acc.rework_runs,
                        "denominator": started,
                        "missing": 0,
                        "total_renders": acc.rework_renders,
                        "total_edges": acc.rework_edges,
                    },
                    "human_intervention": {
                        "numerator": acc.human_intervention_runs,
                        "denominator": started,
                        "missing": 0,
                        "decisions_opened": acc.decisions_opened,
                        "decisions_answered": acc.decisions_answered,
                        "human_aborts": acc.human_aborts,
                    },
                    "cost": {
                        "calls": acc.calls,
                        "observed_calls": acc.observed_calls,
                        "usd": cohort_usd,
                        "known_usd": acc.known_usd,
                        "usd_missing": acc.usd_missing,
                        "runs_without_cost": acc.runs_without_cost,
                    },
                    "verdicts_vs_claims": {
                        "worker_claim_runs": acc.worker_claim_runs,
                        "independent_done_runs": acc.done,
                        "independent_verify_green_runs": acc.independent_verify_green_runs,
                        "independent_review_approve_runs": acc.independent_review_approve_runs,
                        "ground_truth_available": false,
                        "true_success_rate": Value::Null,
                    },
                })
            },
        )
        .collect();

    let unreadable_entry_rows: Vec<Value> = metrics
        .unreadable_entries
        .iter()
        .map(|entry| {
            json!({
                "run": entry.run,
                "exclusion_reason": "unreadable_ledger",
                "detail": entry.reason,
            })
        })
        .collect();

    let no_genesis_rows: Vec<Value> = metrics
        .no_genesis_starts
        .iter()
        .map(|ng| {
            json!({
                "request_id": ng.request_id,
                "run": ng.run,
                "origin": ng.origin,
                "cancelled": ng.cancelled,
                "exclusion_reason": "no_genesis",
            })
        })
        .collect();

    let total_usd = if metrics.usd_missing == 0 {
        json!(metrics.known_usd)
    } else {
        Value::Null
    };
    json!({
        "confirmed_started_runs": confirmed_started,
        "unreadable_runs": metrics.unreadable,
        "unreadable_entries": unreadable_entry_rows,
        "no_genesis_starts": no_genesis_rows,
        "aborted_by_cause": metrics.aborted_by_cause,
        "completion": {
            "numerator": metrics.done,
            "denominator": confirmed_started,
            "missing": metrics.unreadable,
            "rate": ratio_value(metrics.done, confirmed_started),
        },
        "rework": {
            "numerator": rework_runs,
            "denominator": confirmed_started,
            "missing": metrics.unreadable,
            "total_renders": metrics.rework_renders,
            "total_edges": total_rework_edges,
        },
        "human_intervention": {
            "numerator": human_intervention_runs,
            "denominator": confirmed_started,
            "missing": metrics.unreadable,
            "decisions_opened": decisions_opened,
            "decisions_answered": decisions_answered,
            "human_aborts": human_aborts,
        },
        "cost": {
            "calls": metrics.calls,
            "observed_calls": metrics.observed_calls,
            "usd": total_usd,
            "known_usd": metrics.known_usd,
            "usd_missing": metrics.usd_missing,
            "runs_without_cost": metrics.runs_without_cost,
        },
        "verdicts_vs_claims": {
            "worker_claim_runs": worker_claim_runs,
            "independent_done_runs": metrics.done,
            "independent_verify_green_runs": independent_verify_green_runs,
            "independent_review_approve_runs": independent_review_approve_runs,
            "ground_truth_available": false,
            "true_success_rate": Value::Null,
        },
        "comparability": {
            "status": "withheld",
            "causal_claim": "not_declared",
            "reason": "observational_p0_only",
        },
        "cohorts": cohort_rows,
    })
}

fn to_json(opts: &Opts, metrics: &RetroMetrics, recs: &[Recommendation]) -> Value {
    let usd = if metrics.usd_missing == 0 {
        json!(metrics.known_usd)
    } else {
        Value::Null
    };
    let top_reads: Vec<Value> = ranked_counts(&metrics.read_files, 10)
        .into_iter()
        .map(|((skill, file), reads)| json!({"skill": skill, "file": file, "reads": reads}))
        .collect();
    let mut failing_gates_map = Map::new();
    let mut sorted_gates = metrics.failing_gates.clone();
    af_core::sort::by(&mut sorted_gates, &mut |a, b| a.0.cmp(&b.0));
    for (gate, count) in sorted_gates {
        failing_gates_map.insert(gate, json!(count));
    }
    let run_rows: Vec<Value> = metrics
        .runs
        .iter()
        .map(|r| {
            json!({
                "run": r.run,
                "composition": r.composition,
                "treatment_digest": r.treatment_digest,
                "host": r.host,
                "provider": r.provider,
                "models_observed": r.models_observed,
                "exec_args_digest": r.exec_args_digest,
                "base_sha": r.base_sha,
                "af_build": r.af_build,
                "af_build_fingerprint": r.af_build_fingerprint,
                "status": r.status,
                "abort_cause": r.abort_cause,
                "summary_reused": r.summary_reused,
                "worker_claims": r.worker_claims,
                "rework_edges": r.rework_edges,
                "decisions_opened": r.decisions_opened,
                "decisions_answered": r.decisions_answered,
                "verify_total": r.verify_total,
                "verify_failed": r.verify_failed,
                "verify_error": r.verify_error,
                "verify_unavailable": r.verify_unavailable,
                "verify_incomplete": r.verify_incomplete,
                "verify_invalid": r.verify_invalid,
                "verify_flaky": r.verify_flaky,
                "max_same_gate_failures": r.max_same_gate_failures,
                "review_request_changes": r.review_request_changes,
                "rework_renders": r.rework_renders,
                "calls": r.calls,
                "known_usd": r.known_usd,
                "usd_missing": r.usd_missing,
                "effort_drift_calls": r.effort_drift_calls,
                "model_drift_calls": r.model_drift_calls,
                "model_missing": r.model_missing,
                "worker_reviewer_same_model": r.worker_reviewer_same_model,
                "skill_reads": r.skill_reads,
                "duplicate_skill_reads": r.duplicate_skill_reads,
                "budget_over_renders": r.budget_over_renders,
            })
        })
        .collect();
    let rec_rows: Vec<Value> = recs
        .iter()
        .map(|r| {
            json!({
                "code": r.code,
                "severity": r.severity,
                "category": r.category,
                "evidence": r.evidence,
                "action": r.action,
            })
        })
        .collect();
    json!({
        "format": "af-retro/1",
        "read_only": true,
        "run": opts.run,
        "runs_analyzed": metrics.runs.len(),
        "outcomes": {
            "done": metrics.done,
            "aborted": metrics.aborted,
            "active": metrics.active,
            "unreadable": metrics.unreadable,
            "blocked_events": metrics.blocked_events,
            "task_failures": metrics.task_failures,
            "provider_errors": metrics.provider_errors,
        },
        "verify": {
            "total": metrics.verify_total,
            "green": metrics.verify_green,
            "failed": metrics.verify_failed,
            "error": metrics.verify_error,
            "unavailable": metrics.verify_unavailable,
            "incomplete": metrics.verify_incomplete,
            "invalid": metrics.verify_invalid,
            "flaky": metrics.verify_flaky,
            "contract_broken": metrics.contract_broken,
            "test_first": metrics.test_first,
            "retry_thrash_runs": metrics.retry_thrash_runs,
            "max_same_gate_failures_per_run": metrics.max_same_gate_failures_per_run,
            "failing_gates": Value::Object(failing_gates_map),
        },
        "cost": {
            "calls": metrics.calls,
            "usd": usd,
            "known_usd": metrics.known_usd,
            "usd_missing": metrics.usd_missing,
            "effort_drift_calls": metrics.effort_drift_calls,
            "effort_unknown_calls": metrics.effort_unknown_calls,
            "model_drift_calls": metrics.model_drift_calls,
            "model_missing": metrics.model_missing,
        },
        "review": {
            "total": metrics.review_total,
            "approve": metrics.review_approve,
            "request_changes": metrics.review_request_changes,
            "unavailable": metrics.review_unavailable,
            "rework_renders": metrics.rework_renders,
            "ungrounded_findings": metrics.ungrounded_findings,
            "partial_or_failed_coverage": metrics.partial_or_failed_coverage,
            "limit_reached": metrics.review_limit_reached,
            "max_request_changes_per_run": metrics.max_request_changes_per_run,
            "worker_reviewer_same_model_runs": metrics.worker_reviewer_same_model_runs,
        },
        "skills": {
            "renders": metrics.renders,
            "budget_over_renders": metrics.budget_over_renders,
            "truncated_renders": metrics.truncated_renders,
            "total_render_bytes": metrics.total_render_bytes,
            "total_skill_bytes": metrics.total_skill_bytes,
            "skipped_skill_events": metrics.skipped_skill_events,
            "skill_reads": metrics.skill_reads,
            "full_reads": metrics.full_reads,
            "partial_reads": metrics.partial_reads,
            "duplicate_reads": metrics.duplicate_reads,
            "top_read_files": top_reads,
        },
        "observations": build_observations(metrics),
        "runs": run_rows,
        "recommendations": rec_rows,
    })
}

fn to_text(metrics: &RetroMetrics, recs: &[Recommendation]) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "af retro (runs: {}, done: {}, aborted: {}, active: {})",
        metrics.runs.len(),
        metrics.done,
        metrics.aborted,
        metrics.active
    );
    let gates = ranked_counts(&metrics.failing_gates, 3)
        .into_iter()
        .map(|(g, c)| format!("{g} ({c})"))
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(
        out,
        "verify: {} total ({} green, {} failed, {} error, {} unavailable, {} incomplete, {} invalid, {} flaky, {} contract broken) | retry_thrash_runs: {}{}",
        metrics.verify_total,
        metrics.verify_green,
        metrics.verify_failed,
        metrics.verify_error,
        metrics.verify_unavailable,
        metrics.verify_incomplete,
        metrics.verify_invalid,
        metrics.verify_flaky,
        metrics.contract_broken,
        metrics.retry_thrash_runs,
        if gates.is_empty() {
            String::new()
        } else {
            format!(" | top failing gates: {gates}")
        }
    );
    let _ = writeln!(
        out,
        "cost: {} calls | known_usd: ${:.4} | usd_missing: {} | effort_drift: {} | model_drift: {} | model_missing: {}",
        metrics.calls,
        metrics.known_usd,
        metrics.usd_missing,
        metrics.effort_drift_calls,
        metrics.model_drift_calls,
        metrics.model_missing
    );
    let _ = writeln!(
        out,
        "review: {} total ({} approve, {} request-changes, {} unavailable) | rework_renders: {} | ungrounded: {} | same_model_runs: {}",
        metrics.review_total,
        metrics.review_approve,
        metrics.review_request_changes,
        metrics.review_unavailable,
        metrics.rework_renders,
        metrics.ungrounded_findings,
        metrics.worker_reviewer_same_model_runs
    );
    let _ = writeln!(
        out,
        "skills: {} renders ({} over-budget, {} truncated) | {} reads ({} full, {} partial, {} duplicate)",
        metrics.renders,
        metrics.budget_over_renders,
        metrics.truncated_renders,
        metrics.skill_reads,
        metrics.full_reads,
        metrics.partial_reads,
        metrics.duplicate_reads
    );
    if recs.is_empty() {
        out.push_str("recommendations: none\n");
    } else {
        let _ = writeln!(out, "recommendations ({}):", recs.len());
        for rec in recs {
            let _ = writeln!(
                out,
                "- [{}] {}: {} -> {}",
                rec.severity, rec.code, rec.evidence, rec.action
            );
        }
    }
    out
}

pub(crate) fn run(opts: &Opts) -> Outcome {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let runtime = common.join("agent-flow");
    if let Some(replaced) = af_install::active::replaced_runtime(&runtime) {
        return Err((format!("runtime replaced: {}", replaced.path.display()), 2));
    }
    let index = if opts.run.is_none() {
        Some(RunIndex::open(&common).map_err(|e| (format!("cannot open run index: {e}"), 2))?)
    } else {
        None
    };
    let mut ids = match (&opts.run, &index) {
        (Some(run), _) => vec![run.clone()],
        (None, Some(index)) => index
            .ids()
            .map_err(|e| (format!("cannot enumerate runs: {e}"), 2))?,
        _ => Vec::new(),
    };
    af_core::sort::ord(&mut ids);
    let ctl = crate::control::read(&common)
        .map_err(|e| (format!("cannot read control ledger: {e}"), 2))?;
    let mut metrics = RetroMetrics::default();
    let single_run = opts.run.is_some();
    for run_id in &ids {
        let records = match snapshot(&common, run_id, "af retro") {
            Ok(records) => records,
            Err((msg, code)) => {
                if single_run
                    || msg.contains("runtime_replaced")
                    || msg.contains("ledger changed while reading")
                {
                    return Err((msg, code));
                }
                metrics.unreadable = metrics.unreadable.saturating_add(1);
                metrics.unreadable_entries.push(UnreadableRun {
                    run: run_id.clone(),
                    reason: msg,
                });
                continue;
            }
        };
        let run_dir = match RunDir::open(&common, run_id) {
            Ok(dir) => dir,
            Err(e) => {
                let msg = format!("cannot open run {run_id}: {e}");
                if single_run {
                    return Err((msg, 2));
                }
                metrics.unreadable = metrics.unreadable.saturating_add(1);
                metrics.unreadable_entries.push(UnreadableRun {
                    run: run_id.clone(),
                    reason: msg,
                });
                continue;
            }
        };
        let start_req = ctl.as_ref().and_then(|c| c.request_for_run(run_id));
        if let Err((msg, code)) =
            analyze_run_with_request(&mut metrics, run_id, &records, Some(&run_dir), start_req)
        {
            if single_run {
                return Err((msg, code));
            }
            metrics.unreadable = metrics.unreadable.saturating_add(1);
            metrics.unreadable_entries.push(UnreadableRun {
                run: run_id.clone(),
                reason: msg,
            });
        }
    }
    if opts.run.is_none()
        && let Some(ctl_state) = &ctl
    {
        for (req_id, req) in &ctl_state.requests_by_id {
            if !ids.iter().any(|id| id == &req.run) {
                metrics.no_genesis_starts.push(NoGenesisStart {
                    request_id: req_id.clone(),
                    run: req.run.clone(),
                    origin: req.origin.clone(),
                    cancelled: ctl_state.cancellation(req_id).is_some(),
                });
            }
        }
    }
    if let Some(index) = index {
        index
            .validate()
            .map_err(|e| (format!("run index changed: {e}; retry `af retro`"), 2))?;
    }
    let recs = recommendations(&metrics);
    if opts.json {
        Ok((line(&to_json(opts, &metrics, &recs)), 0))
    } else {
        Ok((to_text(&metrics, &recs), 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::ledger::{read, seal_genesis, seal_next};

    const RUN1: &str = "0192f3a4-5b6c-7000-8000-000000000001";
    const RUN2: &str = "0192f3a4-5b6c-7000-8000-000000000002";
    const RUN3: &str = "0192f3a4-5b6c-7000-8000-000000000003";
    const DIGEST: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn rec(run: &str, kind: &str, payload: Value) -> Map<String, Value> {
        json!({
            "ts": "2026-11-24T00:00:00Z",
            "type": kind,
            "run": run,
            "schema": 1,
            "actor": {"kind": "controller"},
            "payload": payload
        })
        .as_object()
        .unwrap()
        .clone()
    }

    fn seal_all(run: &str, rows: Vec<(&str, Value)>) -> Vec<Record> {
        let mut bytes = Vec::new();
        for (idx, (kind, payload)) in rows.into_iter().enumerate() {
            let line = if idx == 0 {
                seal_genesis(run, rec(run, kind, payload)).unwrap()
            } else {
                seal_next(&bytes, run, rec(run, kind, payload)).unwrap()
            };
            bytes.extend_from_slice(&line);
        }
        let parsed = read(&bytes, run);
        assert!(parsed.error.is_none(), "{:?}", parsed.error);
        parsed.ledger.records
    }

    fn run_created() -> Value {
        json!({
            "kit_version": crate::VERSION,
            "render_format": "1",
            "pricing_digest": DIGEST,
            "prompt_protocol_digest": DIGEST,
            "providers": [],
            "host_compat": {"host": "claude", "registered": true, "roles": ["worker"]},
            "enforcement": "none",
            "integration_base_oid": SHA,
            "cost": {"coverage": "none"}
        })
    }

    #[test]
    fn parse_validates_flags_and_rejects_invalid_invocations() {
        assert_eq!(
            parse(&[]),
            Some(Opts {
                run: None,
                json: false
            })
        );
        assert_eq!(
            parse(&["--json"]),
            Some(Opts {
                run: None,
                json: true
            })
        );
        assert_eq!(
            parse(&["--run", RUN1]),
            Some(Opts {
                run: Some(RUN1.to_owned()),
                json: false
            })
        );
        assert_eq!(
            parse(&["--json", "--run", RUN1]),
            Some(Opts {
                run: Some(RUN1.to_owned()),
                json: true
            })
        );
        for bad in [
            &["--run"][..],
            &["--run", "not-a-uuid"],
            &["--run", RUN1, "--run", RUN2],
            &["--json", "--json"],
            &["--unknown"],
            &["extra"],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn analyzes_failures_drift_rework_skill_overhead_and_clean_runs() {
        let troubled = seal_all(
            RUN1,
            vec![
                ("run.created", run_created()),
                (
                    "node.entered",
                    json!({
                        "invocation": "i3", "path": "implement/work", "kind": "agent_step",
                        "scope": "run", "cause": "start", "inputs": {}
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": true, "rerun_seq": null,
                        "observed": [{"gate": "unit", "outcome": "fail", "flaky": true}]
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "observed": [{"gate": "unit", "outcome": "fail", "flaky": false}]
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "c1", "kind": "worker", "model_requested": "claude-opus-5-5",
                        "model_observed": "claude-sonnet-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "low",
                        "model_origin": "explicit", "usd": 0.42, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "c2", "kind": "reviewer", "model_requested": "codex-5-3",
                        "model_observed": "codex-5-3", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "medium", "format": 2,
                        "effort_origin": "explicit", "effort_observed": null,
                        "model_origin": "explicit", "usd": null, "status": "unobserved"
                    }),
                ),
                (
                    "evidence.review",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "verdict": "request-changes",
                        "reviewer": "codex", "angle": "generalist",
                        "provenance": {
                            "provider_path": "/bin/codex", "provider_version": "1",
                            "provider_digest": DIGEST, "template_digest": DIGEST,
                            "render_format": "1"
                        },
                        "coverage": {
                            "total": 4, "reviewed": 2, "skipped": 1, "unmentioned": 1,
                            "excluded": 0, "terminal_state": "partial",
                            "require_full_coverage": true
                        },
                        "grounding": {
                            "findings_total": 3, "findings_grounded": 1,
                            "findings_relocated": 0, "findings_ungrounded": 2,
                            "contradiction_overridden": false
                        }
                    }),
                ),
                (
                    "evidence.review",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "verdict": "request-changes",
                        "reviewer": "codex", "angle": "generalist",
                        "provenance": {
                            "provider_path": "/bin/codex", "provider_version": "1",
                            "provider_digest": DIGEST, "template_digest": DIGEST,
                            "render_format": "1"
                        }
                    }),
                ),
                (
                    "render.emitted",
                    json!({
                        "invocation": "i3", "attempt": 2, "role": "worker",
                        "render_digest": DIGEST, "prefix_digest": DIGEST, "suffix_digest": DIGEST,
                        "prefix_bytes": 1200, "suffix_bytes": 300, "est_tokens": 400,
                        "placement": "user_message", "delivery": "offered",
                        "channel": "continue_context",
                        "render_ref": {"path": "runs/x/render/i3.md", "sha256": DIGEST},
                        "prompt_ref": {"ref": "prompts/work.md", "sha256": DIGEST},
                        "skills": [{"name": "security-audit", "sha256": DIGEST, "bytes": 900, "cause": "attach"}],
                        "budget": {"per_node_max": 500, "used": 900, "over": true},
                        "truncated": ["references/big.md"],
                        "kit_version": crate::VERSION,
                        "rework_reasons": {"reviews": [6], "verify": [2], "withheld_lines": 0, "truncated": false}
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i3", "attempt": 1, "skill": "security-audit",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "partial", "line": 1
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i3", "attempt": 1, "skill": "security-audit",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "partial", "line": 2
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i3", "attempt": 1, "skill": "security-audit",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "partial", "line": 3
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );

        let mut metrics = RetroMetrics::default();
        analyze_run(&mut metrics, RUN1, &troubled, None).unwrap();
        let recs = recommendations(&metrics);
        let codes: Vec<&str> = recs.iter().map(|r| r.code).collect();
        for expected in [
            "repeated_verify_failures",
            "flaky_verify_gates",
            "effort_drift_detected",
            "model_drift_detected",
            "missing_cost_observations",
            "high_review_rework",
            "review_quality_gaps",
            "skill_budget_or_truncation",
            "repeated_skill_read_overhead",
        ] {
            assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
        }
        let body = to_json(
            &Opts {
                run: Some(RUN1.to_owned()),
                json: true,
            },
            &metrics,
            &recs,
        );
        assert_eq!(body["format"], "af-retro/1");
        assert_eq!(body["read_only"], true);
        assert_eq!(body["outcomes"]["done"], 1);
        assert_eq!(body["verify"]["failing_gates"]["unit"], 2);
        assert_eq!(body["cost"]["usd"], Value::Null);
        assert_eq!(body["cost"]["effort_drift_calls"], 1);
        assert_eq!(body["cost"]["model_drift_calls"], 1);
        assert_eq!(body["review"]["ungrounded_findings"], 2);
        assert_eq!(body["skills"]["duplicate_reads"], 2);
        let text = to_text(&metrics, &recs);
        assert!(text.contains("repeated_verify_failures"), "{text}");
        assert!(text.contains("effort_drift: 1"), "{text}");

        let clean = seal_all(
            RUN2,
            vec![
                ("run.created", run_created()),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "green", "reason": null,
                        "stack_id": "rust", "flaky": false, "rerun_seq": null
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "ok1", "kind": "worker", "model_requested": "claude-opus-5-5",
                        "model_observed": "claude-opus-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.15, "status": "observed"
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );
        let mut clean_metrics = RetroMetrics::default();
        analyze_run(&mut clean_metrics, RUN2, &clean, None).unwrap();
        let clean_recs = recommendations(&clean_metrics);
        assert!(
            clean_recs.is_empty(),
            "{:?}",
            clean_recs.iter().map(|r| r.code).collect::<Vec<_>>()
        );
        assert!(to_text(&clean_metrics, &clean_recs).contains("recommendations: none"));
    }

    #[test]
    fn non_fail_verify_outcomes_do_not_trigger_repeated_verify_failures() {
        let records = seal_all(
            RUN1,
            vec![
                ("run.created", run_created()),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "error", "reason": "timeout",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "observed": [{"gate": "unit", "outcome": "error", "flaky": false}]
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "unavailable", "reason": "missing tool",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "observed": [{"gate": "unit", "outcome": "unavailable", "flaky": false}]
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "incomplete", "reason": "interrupted",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "invalid", "reason": "bad receipt",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null
                    }),
                ),
            ],
        );
        let mut metrics = RetroMetrics::default();
        analyze_run(&mut metrics, RUN1, &records, None).unwrap();
        assert_eq!(metrics.active, 1);
        assert_eq!(metrics.verify_total, 4);
        assert_eq!(metrics.verify_failed, 0);
        assert_eq!(metrics.verify_error, 1);
        assert_eq!(metrics.verify_unavailable, 1);
        assert_eq!(metrics.verify_incomplete, 1);
        assert_eq!(metrics.verify_invalid, 1);
        assert!(metrics.failing_gates.is_empty());
        let recs = recommendations(&metrics);
        assert!(
            !recs.iter().any(|r| r.code == "repeated_verify_failures"),
            "{:?}",
            recs.iter().map(|r| r.code).collect::<Vec<_>>()
        );
    }

    #[test]
    fn chunked_and_cross_attempt_skill_reads_are_not_counted_as_duplicates() {
        let r1 = seal_all(
            RUN1,
            vec![
                ("run.created", run_created()),
                (
                    "node.entered",
                    json!({
                        "invocation": "i1", "path": "implement/work", "kind": "agent_step",
                        "scope": "run", "cause": "start", "inputs": {}
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 1, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "full", "line": 1
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 1, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 51, "limit": 50,
                        "coverage": "partial", "line": 2
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 2, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "full", "line": 3
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 2, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "full", "line": 4
                    }),
                ),
                (
                    "render.emitted",
                    json!({
                        "invocation": "i1", "attempt": 2, "role": "worker",
                        "render_digest": DIGEST, "prefix_digest": DIGEST, "suffix_digest": DIGEST,
                        "prefix_bytes": 100, "suffix_bytes": 50, "est_tokens": 40,
                        "placement": "user_message", "delivery": "offered",
                        "channel": "continue_context",
                        "render_ref": {"path": "runs/x/render/i1.md", "sha256": DIGEST},
                        "prompt_ref": {"ref": "prompts/work.md", "sha256": DIGEST},
                        "skills": [],
                        "budget": {"per_node_max": 500, "used": 100, "over": false},
                        "truncated": [],
                        "kit_version": crate::VERSION,
                        "rework_reasons": {"reviews": [1], "verify": [], "withheld_lines": 0, "truncated": false}
                    }),
                ),
                (
                    "run.aborted",
                    json!({
                        "authorized_by": {"kind": "human", "channel": "chat", "session_id": "s1", "turn_ref": null},
                        "recorded_by": {"kind": "agent", "session_id": "s1", "host": "claude"}
                    }),
                ),
            ],
        );
        let r2 = seal_all(
            RUN2,
            vec![
                ("run.created", run_created()),
                (
                    "node.entered",
                    json!({
                        "invocation": "i1", "path": "implement/work", "kind": "agent_step",
                        "scope": "run", "cause": "start", "inputs": {}
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 1, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "full", "line": 1
                    }),
                ),
                (
                    "skill.read",
                    json!({
                        "invocation": "i1", "attempt": 1, "skill": "sec\0a",
                        "file": "SKILL.md", "sha256": DIGEST, "offset": 1, "limit": 50,
                        "coverage": "full", "line": 2
                    }),
                ),
                (
                    "render.emitted",
                    json!({
                        "invocation": "i1", "attempt": 2, "role": "worker",
                        "render_digest": DIGEST, "prefix_digest": DIGEST, "suffix_digest": DIGEST,
                        "prefix_bytes": 100, "suffix_bytes": 50, "est_tokens": 40,
                        "placement": "user_message", "delivery": "offered",
                        "channel": "continue_context",
                        "render_ref": {"path": "runs/x/render/i1.md", "sha256": DIGEST},
                        "prompt_ref": {"ref": "prompts/work.md", "sha256": DIGEST},
                        "skills": [],
                        "budget": {"per_node_max": 500, "used": 100, "over": false},
                        "truncated": [],
                        "kit_version": crate::VERSION,
                        "rework_reasons": {"reviews": [1], "verify": [], "withheld_lines": 0, "truncated": false}
                    }),
                ),
                (
                    "evidence.contract",
                    json!({
                        "task": "t1", "node_invocation": "i1", "closure_digest": DIGEST,
                        "base": {"sha": SHA, "verify_seq": 1},
                        "head": {"sha": SHA, "verify_seq": 2},
                        "base_cases": 3, "cases_lost": 1, "broken": ["head_not_green"]
                    }),
                ),
                (
                    "provider.error",
                    json!({
                        "call_id": "c1", "kind": "reviewer", "category": "rate_limit",
                        "observed_from": "result", "observed_at": "2026-11-24T00:00:00Z"
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );
        let r3 = seal_all(RUN3, vec![("run.created", run_created())]);

        let mut metrics = RetroMetrics::default();
        analyze_run(&mut metrics, RUN1, &r1, None).unwrap();
        analyze_run(&mut metrics, RUN2, &r2, None).unwrap();
        analyze_run(&mut metrics, RUN3, &r3, None).unwrap();

        assert_eq!(metrics.done, 1);
        assert_eq!(metrics.aborted, 1);
        assert_eq!(metrics.active, 1);
        assert_eq!(metrics.duplicate_reads, 2);
        assert_eq!(metrics.max_duplicate_reads_per_run, 1);
        assert_eq!(metrics.rework_renders, 2);
        assert_eq!(metrics.max_rework_renders_per_run, 1);

        let recs = recommendations(&metrics);
        let codes: Vec<&str> = recs.iter().map(|r| r.code).collect();
        assert!(codes.contains(&"contract_regressions"), "{codes:?}");
        assert!(codes.contains(&"provider_or_task_failures"), "{codes:?}");
        assert!(!codes.contains(&"high_review_rework"), "{codes:?}");
        assert!(
            !codes.contains(&"repeated_skill_read_overhead"),
            "{codes:?}"
        );

        let body = to_json(
            &Opts {
                run: None,
                json: true,
            },
            &metrics,
            &recs,
        );
        assert_eq!(body["skills"]["top_read_files"][0]["skill"], "sec\0a");
        assert_eq!(body["skills"]["top_read_files"][0]["file"], "SKILL.md");
    }

    #[test]
    fn emits_model_drift_missing_model_retry_thrash_and_same_model_recommendations() {
        let base = std::env::temp_dir().join(format!(
            "af-retro-receipts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let common = base.join("common");
        let write_receipt = |run: &str, seq: u64, gates: &[(&str, &str)]| -> Value {
            let verify_dir = common.join("agent-flow/runs").join(run).join("verify");
            std::fs::create_dir_all(&verify_dir).unwrap();
            let body = af_core::ledger::canonical(&json!({
                "result": "fail",
                "gates": gates.iter().map(|(id, outcome)| json!({
                    "id": id,
                    "outcome": outcome,
                    "required": true,
                })).collect::<Vec<_>>(),
            }));
            std::fs::write(verify_dir.join(format!("{seq}.json")), &body).unwrap();
            json!({
                "sha256": sha256_hex(&body),
                "bytes": body.len() as u64,
            })
        };

        let r1_rec2 = write_receipt(RUN1, 2, &[("cargo-test", "fail")]);
        let r1_rec3 = write_receipt(RUN1, 3, &[("cargo-test", "fail")]);
        let r1_rec4 = write_receipt(RUN1, 4, &[("cargo-test", "fail")]);
        let thrash_and_same = seal_all(
            RUN1,
            vec![
                ("run.created", run_created()),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r1_rec2
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r1_rec3
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r1_rec4
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "w1", "kind": "worker", "model_requested": "claude-opus-5-5",
                        "model_observed": "claude-sonnet-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.20, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "r1", "kind": "reviewer", "model_requested": "claude-sonnet-5-5",
                        "model_observed": "claude-sonnet-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.12, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "r2", "kind": "reviewer", "model_requested": "gpt-5.3-codex",
                        "model_observed": null, "fallback": null,
                        "kit_version": crate::VERSION, "effort": "medium", "format": 2,
                        "effort_origin": "explicit", "effort_observed": null,
                        "model_origin": "explicit", "usd": 0.05, "status": "observed"
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );

        let dir1 = RunDir::open(&common, RUN1).unwrap();
        let mut m = RetroMetrics::default();
        analyze_run(&mut m, RUN1, &thrash_and_same, Some(&dir1)).unwrap();
        assert_eq!(m.model_drift_calls, 1);
        assert_eq!(m.model_missing, 1);
        assert_eq!(m.retry_thrash_runs, 1);
        assert_eq!(m.max_same_gate_failures_per_run, 3);
        assert_eq!(m.worker_reviewer_same_model_runs, 1);

        let recs = recommendations(&m);
        let find = |code: &str| recs.iter().find(|r| r.code == code);
        let thrash = find("retry_thrash_detected").expect("missing retry_thrash_detected");
        assert_eq!(thrash.severity, "high");
        assert_eq!(thrash.category, "verify");
        assert!(
            thrash.evidence.contains("cargo-test (3x/run)"),
            "{}",
            thrash.evidence
        );

        let drift = find("model_drift_detected").expect("missing model_drift_detected");
        assert_eq!(drift.category, "cost");
        let missing =
            find("missing_model_observations").expect("missing missing_model_observations");
        assert_eq!(missing.category, "cost");
        let same = find("worker_reviewer_same_model").expect("missing worker_reviewer_same_model");
        assert_eq!(same.category, "review");
        assert!(
            same.evidence.contains("claude/claude-sonnet-5-5"),
            "{}",
            same.evidence
        );

        let body = to_json(
            &Opts {
                run: Some(RUN1.to_owned()),
                json: true,
            },
            &m,
            &recs,
        );
        assert_eq!(body["verify"]["retry_thrash_runs"], 1);
        assert_eq!(body["verify"]["max_same_gate_failures_per_run"], 3);
        assert_eq!(body["verify"]["failing_gates"]["cargo-test"], 3);
        assert_eq!(body["cost"]["model_drift_calls"], 1);
        assert_eq!(body["cost"]["model_missing"], 1);
        assert_eq!(body["review"]["worker_reviewer_same_model_runs"], 1);
        let text = to_text(&m, &recs);
        assert!(text.contains("retry_thrash_runs: 1"), "{text}");

        let r2_rec2 = write_receipt(RUN2, 2, &[("unit", "fail"), ("unit", "fail")]);
        let r2_rec3 = write_receipt(RUN2, 3, &[("unit", "fail")]);
        let r2_rec4 = write_receipt(RUN2, 4, &[("unit", "fail")]);
        let r2_rec5 = write_receipt(RUN2, 5, &[("unit", "fail")]);
        let r_a = seal_all(
            RUN2,
            vec![
                ("run.created", run_created()),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r2_rec2
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": 2,
                        "receipt": r2_rec3
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r2_rec4
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": 4,
                        "receipt": r2_rec5
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "wa", "kind": "host", "model_requested": "claude-opus-5-5",
                        "model_observed": "claude-opus-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "ra", "kind": "reviewer", "model_requested": "gpt-5.3-codex",
                        "model_observed": "gpt-5.3-codex", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );

        let write_receipt_full = |run: &str, seq: u64, gates: Value| -> Value {
            let verify_dir = common.join("agent-flow/runs").join(run).join("verify");
            std::fs::create_dir_all(&verify_dir).unwrap();
            let body = af_core::ledger::canonical(&json!({
                "result": "fail",
                "gates": gates,
            }));
            std::fs::write(verify_dir.join(format!("{seq}.json")), &body).unwrap();
            json!({
                "sha256": sha256_hex(&body),
                "bytes": body.len() as u64,
            })
        };
        let r3_rec2 = write_receipt_full(
            RUN3,
            2,
            json!([
                {"id": "fmt", "outcome": "fail", "required": true},
                {"id": "e2e-observe", "outcome": "fail", "required": false, "mode": "observe"},
                {"id": "lint-opt", "outcome": "fail", "required": false}
            ]),
        );
        let r3_rec3 = write_receipt_full(
            RUN3,
            3,
            json!([
                {"id": "clippy", "outcome": "fail", "required": true},
                {"id": "e2e-observe", "outcome": "fail", "required": true, "mode": "observe"},
                {"id": "lint-opt", "outcome": "fail", "required": false}
            ]),
        );
        let r3_rec4 = write_receipt_full(
            RUN3,
            4,
            json!([
                {"id": "cargo-test", "outcome": "fail", "required": true},
                {"id": "e2e-observe", "outcome": "fail", "required": false, "mode": "observe"},
                {"id": "lint-opt", "outcome": "fail", "required": false}
            ]),
        );
        let r_b = seal_all(
            RUN3,
            vec![
                ("run.created", run_created()),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r3_rec2,
                        "observed": [{"gate": "e2e-observe", "outcome": "fail", "flaky": false}]
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r3_rec3,
                        "observed": [{"gate": "e2e-observe", "outcome": "fail", "flaky": false}]
                    }),
                ),
                (
                    "evidence.verify",
                    json!({
                        "sha": SHA, "tree_hash": SHA, "result": "fail", "reason": "exit 1",
                        "stack_id": "rust", "flaky": false, "rerun_seq": null,
                        "receipt": r3_rec4,
                        "observed": [{"gate": "e2e-observe", "outcome": "fail", "flaky": false}]
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "wb", "kind": "worker", "model_requested": "gpt-5.3-codex",
                        "model_observed": "gpt-5.3-codex", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "rb", "kind": "reviewer", "model_requested": "claude-opus-5-5",
                        "model_observed": "claude-opus-5-5", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "wc", "kind": "worker", "model_requested": "prov-a/custom-1",
                        "model_observed": "prov-a/custom-1", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                (
                    "cost.call",
                    json!({
                        "call_id": "rc", "kind": "reviewer", "model_requested": "prov-b/custom-1",
                        "model_observed": "prov-b/custom-1", "fallback": null,
                        "kit_version": crate::VERSION, "effort": "high", "format": 2,
                        "effort_origin": "explicit", "effort_observed": "high",
                        "model_origin": "explicit", "usd": 0.10, "status": "observed"
                    }),
                ),
                ("run.done", json!({"sha": SHA})),
            ],
        );

        let dir2 = RunDir::open(&common, RUN2).unwrap();
        let dir3 = RunDir::open(&common, RUN3).unwrap();
        let mut neg = RetroMetrics::default();
        analyze_run(&mut neg, RUN2, &r_a, Some(&dir2)).unwrap();
        analyze_run(&mut neg, RUN3, &r_b, Some(&dir3)).unwrap();
        assert_eq!(neg.retry_thrash_runs, 0);
        assert_eq!(neg.max_same_gate_failures_per_run, 2);
        assert_eq!(neg.model_drift_calls, 0);
        assert_eq!(neg.model_missing, 0);
        assert_eq!(neg.worker_reviewer_same_model_runs, 0);
        let neg_codes: Vec<&str> = recommendations(&neg).iter().map(|r| r.code).collect();
        for forbidden in [
            "retry_thrash_detected",
            "model_drift_detected",
            "missing_model_observations",
            "worker_reviewer_same_model",
        ] {
            assert!(!neg_codes.contains(&forbidden), "{neg_codes:?}");
        }

        std::fs::write(
            common
                .join("agent-flow/runs")
                .join(RUN1)
                .join("verify/2.json"),
            b"{\"gates\":[{\"id\":\"cargo-test\",\"outcome\":\"fail\"}]}",
        )
        .unwrap();
        let mut tampered = RetroMetrics::default();
        analyze_run(&mut tampered, RUN1, &thrash_and_same, Some(&dir1)).unwrap();
        assert_eq!(tampered.retry_thrash_runs, 0);
        assert_eq!(tampered.max_same_gate_failures_per_run, 2);

        let _ = std::fs::remove_dir_all(&base);
    }
}
