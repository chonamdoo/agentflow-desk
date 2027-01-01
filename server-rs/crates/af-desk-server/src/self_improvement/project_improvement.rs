use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::migrate::DbError;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::{
    ApplyHostRefutationDbInput, CreateImprovementCandidateDbInput, CreateImprovementReportDbInput,
    CreateImprovementReportDbOutcome, DenyImprovementApprovalDbInput,
    ExecuteGeneralImprovementApprovalDbInput, FailImprovementRefutationDbInput,
    ImprovementCandidateRecord, MAX_IMPROVEMENT_CANDIDATES_PER_REPORT,
    SelectImprovementCandidateDbInput, SelectImprovementCandidateDbOutcome, StartRefutationDbInput,
    StartRefutationDbOutcome,
};
use af_desk_db::{read_self_improvement_settings, read_settings_json};
use af_protocol::capabilities::{
    CAPABILITY_UNAVAILABLE_CODE, CapabilityId, CapabilityUnavailableError,
    CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
use af_protocol::project_improvement::{
    CreateImprovementReportRequest, CreateImprovementReportResponse, GetImprovementReportResponse,
    HostRefutationOutcome, ImprovementCandidateRisk, ImprovementCandidateSummary,
    ImprovementFinding, ImprovementMeasurementRecord, ImprovementReport, ImprovementReportSource,
    ImprovementReportStatus, RefutationVerdict, RefuteImprovementCandidateRequest,
    RefuteImprovementCandidateResponse, SelectImprovementCandidateRequest,
    SelectImprovementCandidateResponse, canonical_candidate_evidence_payload,
    contains_report_only_term, is_full_commit_hex, required_refutation_checks,
};
use af_redact::{
    SecretVerdict, inspect_chat_markdown_for_persistence, inspect_json_for_persistence,
    inspect_text_for_persistence,
};
use bytes::Bytes;
use http::header::{ALLOW, CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::batch1_context::db_error_response;
use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, BotTurnOutcome, execute_bot_turn_with_gate,
    prepare_bot_chat_turn, register_active_bot_turn,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::af_cli::delegation::{
    AfDelegationApprovalBinding, AfDelegationOutcome, AfDelegationParams, DelegationOrigin,
    start_af_delegation,
};
use crate::features::read_api::registry::Registry;
use crate::git_env::is_real_git_repo;
use crate::http_primitives::{is_owner_approval_actor, run_db};
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::routes_wave0::json_response_opts;

const REVIEWER_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const PROPOSAL_TURN_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
pub struct ReviewerTurnVerdict {
    pub verdict: RefutationVerdict,
    pub counter_evidence: Vec<String>,
    pub unchecked: Vec<String>,
    pub checks: Vec<String>,
    pub evidence_refs: Vec<String>,
}

pub type ReviewerTurnFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ReviewerTurnVerdict, String>> + Send + 'a>>;

pub trait ImprovementReviewerRunner: Send + Sync {
    fn run_review<'a>(
        &'a self,
        project_id: &'a str,
        reviewer_bot_id: &'a str,
        review_turn_id: &'a str,
        prompt: &'a str,
        timeout: Duration,
    ) -> ReviewerTurnFuture<'a>;
}

#[derive(Debug, Clone)]
pub struct ProposalTurnResult {
    pub proposal_turn_id: String,
    pub report: ImprovementReport,
}

pub type ProposalTurnFuture<'a> =
    Pin<Box<dyn Future<Output = Result<ProposalTurnResult, String>> + Send + 'a>>;

pub trait ImprovementProposalRunner: Send + Sync {
    fn run_proposal<'a>(
        &'a self,
        bot_id: &'a str,
        project_id: &'a str,
        conversation_id: &'a str,
        proposal_turn_id: &'a str,
        prompt: &'a str,
        timeout: Duration,
    ) -> ProposalTurnFuture<'a>;
}

fn verify_bot_project_workspace_on_db(
    db: &DeskDb,
    bot_id: &str,
    project_id: &str,
) -> Result<PathBuf, DbError> {
    let flag_key = format!("bot_project_id:{bot_id}");
    let bound_project = db
        .get_policy_flag(&flag_key)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if bound_project.as_deref() != Some(project_id) {
        return Err(DbError::Conflict {
            code: "reviewer_mismatch",
            message: format!("Bot {bot_id} is not bound to project {project_id}"),
        });
    }
    let project = db.get_project(project_id)?;
    let expected_dir =
        std::fs::canonicalize(Path::new(&project.path)).map_err(|_| DbError::Conflict {
            code: "reviewer_unavailable",
            message: "Target project workspace path is unavailable".to_string(),
        })?;
    let resolved_dir = db
        .resolve_bot_project_dir(bot_id)?
        .ok_or_else(|| DbError::Conflict {
            code: "reviewer_unavailable",
            message: "Bot workspace directory could not be resolved".to_string(),
        })?;
    let resolved_canon = std::fs::canonicalize(&resolved_dir).map_err(|_| DbError::Conflict {
        code: "reviewer_unavailable",
        message: "Bot workspace directory is unavailable".to_string(),
    })?;
    if resolved_canon != expected_dir {
        return Err(DbError::Conflict {
            code: "reviewer_mismatch",
            message: "Bot workspace does not match target project workspace".to_string(),
        });
    }
    Ok(expected_dir)
}

fn verify_turn_cwd_matches_project(
    turn_cwd: Option<&Path>,
    expected_dir: &Path,
) -> Result<(), String> {
    let Some(cwd) = turn_cwd else {
        return Err("bot turn missing target project workspace cwd".to_string());
    };
    let canon = std::fs::canonicalize(cwd)
        .map_err(|err| format!("bot turn workspace cwd unreadable: {err}"))?;
    if canon != expected_dir {
        return Err("bot turn workspace cwd does not match target project".to_string());
    }
    Ok(())
}

struct RealBotImprovementReviewerRunner {
    runtime: BotChatRuntime,
}

impl ImprovementReviewerRunner for RealBotImprovementReviewerRunner {
    fn run_review<'a>(
        &'a self,
        project_id: &'a str,
        reviewer_bot_id: &'a str,
        review_turn_id: &'a str,
        prompt: &'a str,
        timeout: Duration,
    ) -> ReviewerTurnFuture<'a> {
        Box::pin(async move {
            let body = json!({
                "content": prompt,
                "projectId": project_id,
                "conversationId": format!("impr-rev-{review_turn_id}"),
                "clientMessageId": format!("impr:rev:{review_turn_id}"),
                "deepDrill": false,
            });
            let bot_id_prep = reviewer_bot_id.to_string();
            let pid_prep = project_id.to_string();
            let (expected_dir, maybe_turn) = run_db(&self.runtime.db, move |db| {
                let expected = verify_bot_project_workspace_on_db(db, &bot_id_prep, &pid_prep)?;
                let (_, maybe_turn) =
                    prepare_bot_chat_turn(db, &bot_id_prep, &body, BotChatOrigin::Routine)?;
                Ok((expected, maybe_turn))
            })
            .await
            .map_err(|err| format!("reviewer turn prepare failed: {err}"))?;
            let Some(turn) = maybe_turn else {
                return Err("reviewer turn was not created".to_string());
            };
            verify_turn_cwd_matches_project(turn.direct_cwd(), &expected_dir)?;
            let (_guard, mut cancel_rx) =
                register_active_bot_turn(&self.runtime.state, turn.conversation_id.clone());
            let run_result = tokio::time::timeout(
                timeout,
                execute_bot_turn_with_gate(&self.runtime, &turn, Some(&mut cancel_rx), None),
            )
            .await
            .map_err(|_| "reviewer turn timed out".to_string())?
            .map_err(|err| format!("reviewer turn failed ({}): {}", err.code, err.message))?;
            match run_result {
                BotTurnOutcome::Completed(raw_text) => parse_reviewer_verdict_json(&raw_text),
                BotTurnOutcome::Deferred { reason } => {
                    Err(format!("reviewer turn deferred: {reason}"))
                }
            }
        })
    }
}

struct RealBotImprovementProposalRunner {
    runtime: BotChatRuntime,
}

impl ImprovementProposalRunner for RealBotImprovementProposalRunner {
    fn run_proposal<'a>(
        &'a self,
        bot_id: &'a str,
        project_id: &'a str,
        conversation_id: &'a str,
        proposal_turn_id: &'a str,
        prompt: &'a str,
        timeout: Duration,
    ) -> ProposalTurnFuture<'a> {
        Box::pin(async move {
            let body = json!({
                "content": prompt,
                "projectId": project_id,
                "conversationId": conversation_id,
                "clientMessageId": format!("impr:prop:{proposal_turn_id}"),
                "deepDrill": false,
            });
            let bot_id_prep = bot_id.to_string();
            let pid_prep = project_id.to_string();
            let (expected_dir, maybe_turn) = run_db(&self.runtime.db, move |db| {
                let expected = verify_bot_project_workspace_on_db(db, &bot_id_prep, &pid_prep)?;
                let (_, maybe_turn) =
                    prepare_bot_chat_turn(db, &bot_id_prep, &body, BotChatOrigin::Routine)?;
                Ok((expected, maybe_turn))
            })
            .await
            .map_err(|err| format!("proposal turn prepare failed: {err}"))?;
            let Some(turn) = maybe_turn else {
                return Err("proposal turn was not created".to_string());
            };
            verify_turn_cwd_matches_project(turn.direct_cwd(), &expected_dir)?;
            let (_guard, mut cancel_rx) =
                register_active_bot_turn(&self.runtime.state, turn.conversation_id.clone());
            let run_result = tokio::time::timeout(
                timeout,
                execute_bot_turn_with_gate(&self.runtime, &turn, Some(&mut cancel_rx), None),
            )
            .await
            .map_err(|_| "proposal turn timed out".to_string())?
            .map_err(|err| format!("proposal turn failed ({}): {}", err.code, err.message))?;
            match run_result {
                BotTurnOutcome::Completed(raw_text) => {
                    let candidate = strip_optional_json_fence(&raw_text);
                    let report: ImprovementReport = serde_json::from_str(candidate)
                        .map_err(|err| format!("invalid proposal report JSON: {err}"))?;
                    report
                        .validate("report")
                        .map_err(|err| format!("invalid proposal report: {err}"))?;
                    Ok(ProposalTurnResult {
                        proposal_turn_id: proposal_turn_id.to_string(),
                        report,
                    })
                }
                BotTurnOutcome::Deferred { reason } => {
                    Err(format!("proposal turn deferred: {reason}"))
                }
            }
        })
    }
}

fn strip_optional_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_open) = trimmed.strip_prefix("```json")
        && let Some(inner) = after_open.trim_start().strip_suffix("```")
    {
        return inner.trim();
    }
    if let Some(after_open) = trimmed.strip_prefix("```")
        && let Some(inner) = after_open.trim_start().strip_suffix("```")
    {
        return inner.trim();
    }
    trimmed
}

fn read_required_string_list(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let Some(val) = obj.get(key) else {
        return Err(format!("reviewer verdict missing required field '{key}'"));
    };
    let Some(arr) = val.as_array() else {
        return Err(format!(
            "reviewer verdict field '{key}' must be an array of strings"
        ));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(s) = item.as_str() else {
            return Err(format!(
                "reviewer verdict field '{key}[{idx}]' must be a string"
            ));
        };
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

fn read_strict_string_list(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let Some(val) = obj.get(key) else {
        return Ok(Vec::new());
    };
    let Some(arr) = val.as_array() else {
        return Err(format!(
            "reviewer verdict field '{key}' must be an array of strings"
        ));
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(s) = item.as_str() else {
            return Err(format!(
                "reviewer verdict field '{key}[{idx}]' must be a string"
            ));
        };
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

fn read_strict_optional_string(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    let Some(val) = obj.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(s) = val.as_str() else {
        return Err(format!("reviewer verdict field '{key}' must be a string"));
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

pub fn parse_reviewer_verdict_json(raw: &str) -> Result<ReviewerTurnVerdict, String> {
    let candidate = strip_optional_json_fence(raw);
    let parsed: Value = serde_json::from_str(candidate)
        .map_err(|err| format!("invalid reviewer verdict JSON: {err}"))?;
    let Some(obj) = parsed.as_object() else {
        return Err("reviewer verdict must be a JSON object".to_string());
    };
    let Some(verdict_raw) = obj.get("verdict").and_then(Value::as_str) else {
        return Err("reviewer verdict missing 'verdict' field".to_string());
    };
    let verdict = match verdict_raw.trim() {
        "proceed" => RefutationVerdict::Proceed,
        "keep" | "reject" => RefutationVerdict::Keep,
        "needs_check" => RefutationVerdict::NeedsCheck,
        other => {
            return Err(format!("invalid reviewer verdict value: {other}"));
        }
    };
    let mut counter_evidence = read_strict_string_list(obj, "counterEvidence")?;
    if let Some(single) = read_strict_optional_string(obj, "counterexample")?
        && !counter_evidence.iter().any(|c| c == &single)
    {
        counter_evidence.push(single);
    }
    let unchecked = read_strict_string_list(obj, "unchecked")?;
    let checks = read_required_string_list(obj, "checks")?;
    let evidence_refs = read_required_string_list(obj, "evidenceRefs")?;
    let _ = read_strict_optional_string(obj, "reasonCode")?;
    if verdict == RefutationVerdict::Proceed {
        if checks.is_empty() {
            return Err("reviewer verdict 'proceed' requires non-empty 'checks' array".to_string());
        }
        if evidence_refs.is_empty() {
            return Err(
                "reviewer verdict 'proceed' requires non-empty 'evidenceRefs' array".to_string(),
            );
        }
    }
    Ok(ReviewerTurnVerdict {
        verdict,
        counter_evidence,
        unchecked,
        checks,
        evidence_refs,
    })
}

fn build_reviewer_prompt(
    project_id: &str,
    cand: &ImprovementCandidateRecord,
    host_verified_refs: bool,
    host_counter_evidence: &[String],
    host_unchecked: &[String],
) -> String {
    let required_checks = required_refutation_checks(&cand.check_scope);
    let payload = json!({
        "projectId": project_id,
        "reportId": cand.report_id,
        "revision": cand.revision,
        "candidateId": cand.candidate_id,
        "checkKey": cand.check_key,
        "checkScope": cand.check_scope,
        "target": cand.target,
        "task": cand.task,
        "risk": cand.risk.as_str(),
        "baseSha": cand.base_sha,
        "evidenceDigest": cand.evidence_digest,
        "measurementIds": cand.measurement_ids,
        "evidenceRefs": cand.evidence_refs,
        "requiredChecks": required_checks,
        "hostVerifiedRefs": host_verified_refs,
        "hostCounterEvidence": host_counter_evidence,
        "hostUnchecked": host_unchecked,
    });
    format!(
        "You are an independent reviewer refuting a project improvement candidate. \
         Respond with ONLY a single JSON object matching: \
         {{\"verdict\":\"proceed\"|\"keep\"|\"reject\"|\"needs_check\",\"counterexample\":\"optional\",\"checks\":[\"...\"],\"evidenceRefs\":[\"...\"],\"unchecked\":[\"...\"],\"reasonCode\":\"optional\"}}. \
         Both 'checks' and 'evidenceRefs' are required arrays; 'proceed' must cover every entry in requiredChecks and cite matching evidenceRefs. \
         Do not approve unverified evidence or missing commits. Candidate:\n{}",
        serde_json::to_string(&payload).unwrap_or_default()
    )
}

fn merge_unique_strings(base: &mut Vec<String>, extra: Vec<String>) {
    for item in extra {
        if !base.contains(&item) {
            base.push(item);
        }
    }
}

struct RefutationTaskTarget {
    project_id: String,
    project_path: String,
    report_id: String,
    candidate_id: String,
    review_turn_id: String,
    reviewer_id: String,
}

fn is_transient_sqlite_lock_error(err: &DbError) -> bool {
    match err {
        DbError::Sqlite(af_desk_db::rusqlite::Error::SqliteFailure(inner, _)) => matches!(
            inner.code,
            af_desk_db::rusqlite::ErrorCode::DatabaseBusy
                | af_desk_db::rusqlite::ErrorCode::DatabaseLocked
        ),
        _ => false,
    }
}

fn redact_log_detail(raw: &str) -> String {
    match inspect_text_for_persistence(raw) {
        SecretVerdict::Clean => af_redact::redact_sensitive_text(raw),
        SecretVerdict::Sensitive { .. } | SecretVerdict::Indeterminate { .. } => {
            "detail redacted".to_string()
        }
    }
}

async fn recover_refutation_failure(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    target: &RefutationTaskTarget,
    reason_code: &str,
    detail: &str,
) {
    let safe_log_detail = redact_log_detail(detail);
    eprintln!(
        "project_improvement refutation failed for {}/{} ({}): {safe_log_detail}",
        target.report_id, target.candidate_id, target.review_turn_id
    );
    let backoffs = [Duration::from_millis(50), Duration::from_millis(150)];
    let det = detail.chars().take(500).collect::<String>();
    for attempt in 0..=backoffs.len() {
        let rec_db = Arc::clone(db);
        let pid = target.project_id.clone();
        let rid = target.report_id.clone();
        let cid = target.candidate_id.clone();
        let rev_id = target.reviewer_id.clone();
        let turn_id = target.review_turn_id.clone();
        let rcode = reason_code.to_string();
        let det_attempt = det.clone();
        let recovered = tokio::task::spawn_blocking(move || {
            rec_db.fail_improvement_refutation(FailImprovementRefutationDbInput {
                project_id: &pid,
                report_id: &rid,
                candidate_id: &cid,
                reviewer_id: &rev_id,
                review_turn_id: &turn_id,
                reason_code: &rcode,
                detail: &det_attempt,
            })
        })
        .await;
        match recovered {
            Ok(Ok(true)) => {
                sync_db_events_and_notify(db, realtime).await;
                return;
            }
            Ok(Ok(false)) => return,
            Ok(Err(err)) => {
                if attempt < backoffs.len() && is_transient_sqlite_lock_error(&err) {
                    tokio::time::sleep(backoffs[attempt]).await;
                    continue;
                }
                if matches!(
                    &err,
                    DbError::InvalidInput {
                        code: "secret_detected" | "secret_inspection_indeterminate",
                        ..
                    }
                ) {
                    let rec_db = Arc::clone(db);
                    let pid = target.project_id.clone();
                    let rid = target.report_id.clone();
                    let cid = target.candidate_id.clone();
                    let rev_id = target.reviewer_id.clone();
                    let turn_id = target.review_turn_id.clone();
                    let rcode = reason_code.to_string();
                    if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                        rec_db.fail_improvement_refutation(FailImprovementRefutationDbInput {
                            project_id: &pid,
                            report_id: &rid,
                            candidate_id: &cid,
                            reviewer_id: &rev_id,
                            review_turn_id: &turn_id,
                            reason_code: &rcode,
                            detail: "reviewer execution failed (detail redacted)",
                        })
                    })
                    .await
                    {
                        sync_db_events_and_notify(db, realtime).await;
                    }
                    return;
                }
                let safe_err = redact_log_detail(&err.to_string());
                eprintln!(
                    "project_improvement fail-closed recovery DB write failed for {}/{} ({}) on attempt {}: {safe_err}",
                    target.report_id,
                    target.candidate_id,
                    target.review_turn_id,
                    attempt + 1
                );
                return;
            }
            Err(join_err) => {
                let safe_join_err = redact_log_detail(&join_err.to_string());
                eprintln!(
                    "project_improvement fail-closed recovery task panicked for {}/{} ({}): {safe_join_err}",
                    target.report_id, target.candidate_id, target.review_turn_id
                );
                return;
            }
        }
    }
}

pub fn is_safe_evidence_ref(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed != raw {
        return false;
    }
    if trimmed.chars().any(char::is_control) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("://")
        || lower.starts_with("file:")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("ftp:")
    {
        return false;
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.starts_with('~')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return false;
    }
    true
}

fn check_scope_for_check(check: &str) -> &'static str {
    match check {
        "tests" | "ci" | "unused_code" | "backlog" => "coding",
        _ => "general",
    }
}

fn resolve_project_head_commit(repo_path: &str) -> Option<String> {
    let trimmed = repo_path.trim();
    if trimmed.is_empty() || !Path::new(trimmed).is_dir() {
        return None;
    }
    let out = crate::git_env::git_std_command()
        .arg("-C")
        .arg(trimmed)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8(out.stdout)
        .ok()?
        .trim()
        .to_ascii_lowercase();
    if is_full_commit_hex(&sha) {
        Some(sha)
    } else {
        None
    }
}

fn classify_risk(finding: &ImprovementFinding) -> ImprovementCandidateRisk {
    let combined = format!(
        "{} {} {}",
        finding.check, finding.target, finding.reason_code
    );
    if finding.check == "backlog" || contains_report_only_term(&combined) {
        return ImprovementCandidateRisk::High;
    }
    if matches!(
        finding.check.as_str(),
        "tests" | "ci" | "tools" | "compute" | "performance"
    ) {
        return ImprovementCandidateRisk::Medium;
    }
    ImprovementCandidateRisk::Low
}

fn report_capability_unavailable(
    ctx: &Batch3Context<'_>,
    capability: CapabilityId,
) -> Response<Full<Bytes>> {
    let body = CapabilityUnavailableError {
        error: CapabilityUnavailableErrorBody {
            code: CAPABILITY_UNAVAILABLE_CODE.to_string(),
            message: "This feature is turned off.".to_string(),
            capability: capability.id().to_string(),
            reason: CapabilityUnavailableReason::Disabled,
        },
    };
    json_response_opts(
        StatusCode::SERVICE_UNAVAILABLE,
        &body,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn ensure_owner_write(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    if !is_owner_approval_actor(ctx.actor) {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the local owner can modify project improvement reports",
        ));
    }
    None
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn method_not_allowed(ctx: &Batch3Context<'_>, allow: &'static str) -> Response<Full<Bytes>> {
    let mut resp = ctx.err(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "HTTP method is not allowed for this route",
    );
    resp.headers_mut()
        .insert(ALLOW, HeaderValue::from_static(allow));
    with_no_store(resp)
}

fn map_db_err(ctx: &Batch3Context<'_>, err: DbError) -> Response<Full<Bytes>> {
    let resp = match err {
        DbError::NotFound { message, .. } => {
            ctx.err(StatusCode::NOT_FOUND, "report_not_found", &message)
        }
        DbError::Forbidden { code, message } => ctx.err(StatusCode::FORBIDDEN, code, &message),
        DbError::Conflict { code, message } => ctx.err(StatusCode::CONFLICT, code, &message),
        DbError::InvalidInput { code, message } => {
            let mapped = if code == "invalid_verdict" {
                "invalid_request"
            } else {
                code
            };
            ctx.err(StatusCode::BAD_REQUEST, mapped, &message)
        }
        other => ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            &other.to_string(),
        ),
    };
    with_no_store(resp)
}

async fn resolve_accessible_project_with_public_id(
    ctx: &Batch3Context<'_>,
    requested_project_id: &str,
) -> Result<(String, String, String), Box<Response<Full<Bytes>>>> {
    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    let req_pid = requested_project_id.to_string();
    let res = run_db(ctx.db, move |db| {
        let aliases = Registry::aliases(db)?;
        if scope.is_restricted() && !scope.allows(Some(&req_pid), &aliases) {
            return Err(DbError::NotFound {
                code: "report_not_found",
                message: "Project not found".to_string(),
            });
        }
        let mut storage_id = req_pid;
        aliases.storage_id(&mut storage_id);
        let project = db.get_project(&storage_id).map_err(|_| DbError::NotFound {
            code: "report_not_found",
            message: "Project not found".to_string(),
        })?;
        let mut public_id = project.id.clone();
        aliases.public_id(&mut public_id);
        Ok((project.id, public_id, project.path))
    })
    .await;
    res.map_err(|_| {
        Box::new(with_no_store(ctx.err(
            StatusCode::NOT_FOUND,
            "report_not_found",
            "Improvement report or project not found",
        )))
    })
}

async fn resolve_accessible_project_id(
    ctx: &Batch3Context<'_>,
    requested_project_id: &str,
) -> Result<(String, String), Box<Response<Full<Bytes>>>> {
    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    let req_pid = requested_project_id.to_string();
    let res = run_db(ctx.db, move |db| {
        let aliases = Registry::aliases(db)?;
        if scope.is_restricted() && !scope.allows(Some(&req_pid), &aliases) {
            return Err(DbError::NotFound {
                code: "report_not_found",
                message: "Project not found".to_string(),
            });
        }
        let mut storage_id = req_pid;
        aliases.storage_id(&mut storage_id);
        let project = db.get_project(&storage_id).map_err(|_| DbError::NotFound {
            code: "report_not_found",
            message: "Project not found".to_string(),
        })?;
        Ok((project.id, project.path))
    })
    .await;
    res.map_err(|_| {
        Box::new(with_no_store(ctx.err(
            StatusCode::NOT_FOUND,
            "report_not_found",
            "Improvement report or project not found",
        )))
    })
}

fn check_secret_verdict_msg(
    verdict: SecretVerdict,
    field: &str,
) -> Result<(), (&'static str, String)> {
    match verdict {
        SecretVerdict::Clean => Ok(()),
        SecretVerdict::Sensitive { reason } => Err((
            "secret_detected",
            format!("Secret detected in {field}: {reason}"),
        )),
        SecretVerdict::Indeterminate { reason } => Err((
            "secret_inspection_indeterminate",
            format!("Secret inspection indeterminate in {field}: {reason}"),
        )),
    }
}

fn inspect_string_clean_for_report(text: &str, field: &str) -> Result<(), (&'static str, String)> {
    check_secret_verdict_msg(inspect_text_for_persistence(text), field)?;
    check_secret_verdict_msg(inspect_chat_markdown_for_persistence(text), field)
}

fn inspect_report_for_persistence(
    report: &ImprovementReport,
    report_json: &str,
    message_content: &str,
) -> Result<(), (&'static str, String)> {
    check_secret_verdict_msg(inspect_json_for_persistence(report_json), "report")?;
    inspect_string_clean_for_report(message_content, "messageContent")?;
    for (idx, m) in report.measurements.iter().enumerate() {
        inspect_string_clean_for_report(&m.id, &format!("measurements[{idx}].id"))?;
        inspect_string_clean_for_report(&m.target, &format!("measurements[{idx}].target"))?;
        inspect_string_clean_for_report(&m.metric, &format!("measurements[{idx}].metric"))?;
        inspect_string_clean_for_report(&m.unit, &format!("measurements[{idx}].unit"))?;
        inspect_string_clean_for_report(&m.rollback, &format!("measurements[{idx}].rollback"))?;
        for (ri, r) in m.reproduce.iter().enumerate() {
            inspect_string_clean_for_report(r, &format!("measurements[{idx}].reproduce[{ri}]"))?;
        }
        for (ei, e) in m.before.evidence_refs.iter().enumerate() {
            inspect_string_clean_for_report(
                e,
                &format!("measurements[{idx}].before.evidenceRefs[{ei}]"),
            )?;
        }
        if let Some(ref after) = m.after {
            for (ei, e) in after.evidence_refs.iter().enumerate() {
                inspect_string_clean_for_report(
                    e,
                    &format!("measurements[{idx}].after.evidenceRefs[{ei}]"),
                )?;
            }
        }
        for (si, s) in m.verified_scope.iter().enumerate() {
            inspect_string_clean_for_report(
                s,
                &format!("measurements[{idx}].verifiedScope[{si}]"),
            )?;
        }
        for (si, s) in m.unverified_scope.iter().enumerate() {
            inspect_string_clean_for_report(
                s,
                &format!("measurements[{idx}].unverifiedScope[{si}]"),
            )?;
        }
    }
    for (idx, f) in report.findings.iter().enumerate() {
        inspect_string_clean_for_report(&f.check, &format!("findings[{idx}].check"))?;
        inspect_string_clean_for_report(&f.target, &format!("findings[{idx}].target"))?;
        inspect_string_clean_for_report(&f.reason_code, &format!("findings[{idx}].reasonCode"))?;
    }
    for (idx, g) in report.gaps.iter().enumerate() {
        inspect_string_clean_for_report(&g.check, &format!("gaps[{idx}].check"))?;
        inspect_string_clean_for_report(&g.target, &format!("gaps[{idx}].target"))?;
        inspect_string_clean_for_report(&g.reason_code, &format!("gaps[{idx}].reasonCode"))?;
    }
    Ok(())
}

fn parse_report_from_message_events(
    tool_events_json: Option<&str>,
) -> Option<(ImprovementReport, Option<String>)> {
    let raw = tool_events_json?;
    let Value::Array(items) = serde_json::from_str::<Value>(raw).ok()? else {
        return None;
    };
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj.get("kind").and_then(Value::as_str) != Some("project_improvement_report") {
            continue;
        }
        let Some(report_val) = obj.get("report") else {
            continue;
        };
        let marker_proposal_turn_id = obj
            .get("proposalTurnId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if let Ok(parsed) = serde_json::from_value::<ImprovementReport>(report_val.clone())
            && parsed.validate("report").is_ok()
        {
            return Some((parsed, marker_proposal_turn_id));
        }
    }
    None
}

struct BuildCandidatesInput<'a> {
    storage_pid: &'a str,
    report: &'a ImprovementReport,
    bot_id: &'a str,
    proposal_turn_id: Option<&'a str>,
    verified_tool_calls: &'a HashSet<String>,
    verified_refs_by_check: &'a HashSet<(String, String)>,
    verified_measurement_ids: &'a HashSet<String>,
    current_head_sha: Option<&'a str>,
}

fn build_candidates_from_report(
    input: BuildCandidatesInput<'_>,
) -> Vec<CreateImprovementCandidateDbInput> {
    let BuildCandidatesInput {
        storage_pid,
        report,
        bot_id,
        proposal_turn_id,
        verified_tool_calls,
        verified_refs_by_check,
        verified_measurement_ids,
        current_head_sha,
    } = input;
    let mut out = Vec::new();
    for (idx, finding) in report
        .findings
        .iter()
        .take(MAX_IMPROVEMENT_CANDIDATES_PER_REPORT)
        .enumerate()
    {
        let mut measurement_ids = Vec::new();
        let mut measurement_records: Vec<&ImprovementMeasurementRecord> = Vec::new();
        let mut evidence_refs = Vec::new();
        let mut verified_refs = Vec::new();
        let mut unverified_refs = Vec::new();
        let mut all_measurements_verified = !finding.measurement_ids.is_empty();
        for mid in &finding.measurement_ids {
            if let Some(record) = report.measurements.iter().find(|m| &m.id == mid) {
                measurement_ids.push(mid.clone());
                measurement_records.push(record);
                if record.project_id != storage_pid
                    || record.check != finding.check
                    || record.target != finding.target
                    || !verified_measurement_ids.contains(mid)
                {
                    all_measurements_verified = false;
                }
                for r in record
                    .before
                    .evidence_refs
                    .iter()
                    .chain(record.after.iter().flat_map(|a| a.evidence_refs.iter()))
                {
                    if !evidence_refs.contains(r) {
                        evidence_refs.push(r.clone());
                    }
                    if !is_safe_evidence_ref(r) {
                        unverified_refs.push(r.clone());
                        continue;
                    }
                    let is_verified = if finding.check == "tools" {
                        verified_tool_calls.contains(r)
                    } else if matches!(finding.check.as_str(), "tests" | "ci") {
                        report.commit.as_deref().is_some_and(is_full_commit_hex)
                            && verified_refs_by_check.contains(&(finding.check.clone(), r.clone()))
                    } else {
                        verified_refs_by_check.contains(&(finding.check.clone(), r.clone()))
                    };
                    if is_verified && verified_measurement_ids.contains(mid) {
                        if !verified_refs.contains(r) {
                            verified_refs.push(r.clone());
                        }
                    } else {
                        unverified_refs.push(r.clone());
                    }
                }
            } else {
                all_measurements_verified = false;
                unverified_refs.push(mid.clone());
            }
        }
        let scope = check_scope_for_check(&finding.check);
        let commit_ok =
            scope != "coding" || report.commit.as_deref().is_some_and(is_full_commit_hex);
        let head_unreadable = scope == "coding" && commit_ok && current_head_sha.is_none();
        let head_drifted = scope == "coding"
            && commit_ok
            && current_head_sha.is_some_and(|head| report.commit.as_deref() != Some(head));
        let all_verified = !evidence_refs.is_empty()
            && unverified_refs.is_empty()
            && all_measurements_verified
            && commit_ok
            && !head_unreadable
            && !head_drifted;
        let reason_code = if !commit_ok {
            "missing_commit"
        } else if head_unreadable {
            "head_unreadable"
        } else if head_drifted {
            "stale_base_sha"
        } else if !all_verified {
            "evidence_unverified"
        } else {
            "refutation_required"
        };
        let digest_payload = canonical_candidate_evidence_payload(
            storage_pid,
            finding,
            report.commit.as_deref(),
            &measurement_ids,
            &evidence_refs,
            &verified_refs,
            &measurement_records,
        );
        let evidence_digest = sha256_lower_hex(digest_payload.as_bytes());
        let task = format!(
            "Check={} Target={} Reason={} Measurements={}",
            finding.check,
            finding.target,
            finding.reason_code,
            if measurement_ids.is_empty() {
                "none".to_string()
            } else {
                measurement_ids.join(",")
            }
        );
        out.push(CreateImprovementCandidateDbInput {
            candidate_id: format!("cand-{}", idx + 1),
            check_scope: scope.to_string(),
            check_key: finding.check.clone(),
            action_kind: if scope == "coding" {
                "code_delegation".to_string()
            } else if finding.check == "recurrence" {
                "lesson_add".to_string()
            } else if finding.check == "history" {
                "bot_instruction_proposal".to_string()
            } else {
                "doc_draft".to_string()
            },
            target: finding.target.clone(),
            task,
            risk: classify_risk(finding),
            base_sha: if scope == "coding" {
                report.commit.clone()
            } else {
                None
            },
            evidence_digest,
            measurement_ids,
            evidence_refs,
            verified_evidence: json!({
                "verifiedRefs": verified_refs,
                "unverifiedRefs": unverified_refs,
                "verified": all_verified,
            }),
            proposal_turn_id: proposal_turn_id.map(ToString::to_string),
            proposer_id: bot_id.to_string(),
            reason_code: Some(reason_code.to_string()),
        });
    }
    out
}

fn summarize_report_message(report: &ImprovementReport, candidate_count: usize) -> String {
    format!(
        "Project improvement report for {} ({} candidate(s), refutation required before action).",
        report.project_id, candidate_count
    )
}

struct PersistVerifiedReportInput<'a> {
    db: &'a Arc<DeskDb>,
    realtime: &'a Arc<Batch4State>,
    storage_pid: &'a str,
    project_path: &'a str,
    bot_id: &'a str,
    conversation_id: &'a str,
    client_message_id: &'a str,
    source_kind: &'a str,
    source_message_id: Option<&'a str>,
    proposal_turn_id: Option<&'a str>,
    resolved_report: &'a ImprovementReport,
}

async fn persist_verified_report(
    input: PersistVerifiedReportInput<'_>,
) -> Result<CreateImprovementReportResponse, DbError> {
    let PersistVerifiedReportInput {
        db,
        realtime,
        storage_pid,
        project_path,
        bot_id,
        conversation_id,
        client_message_id,
        source_kind,
        source_message_id,
        proposal_turn_id,
        resolved_report,
    } = input;
    let report_json = serde_json::to_string(resolved_report)?;
    let message_content = summarize_report_message(
        resolved_report,
        resolved_report
            .findings
            .len()
            .min(MAX_IMPROVEMENT_CANDIDATES_PER_REPORT),
    );
    if let Err((code, message)) =
        inspect_report_for_persistence(resolved_report, &report_json, &message_content)
    {
        return Err(DbError::InvalidInput { code, message });
    }
    let payload_sha256 = sha256_lower_hex(
        serde_json::to_string(&json!({
            "projectId": storage_pid,
            "botId": bot_id,
            "conversationId": conversation_id,
            "clientMessageId": client_message_id,
            "sourceKind": source_kind,
            "sourceMessageId": source_message_id,
            "proposalTurnId": proposal_turn_id,
            "report": resolved_report,
        }))
        .unwrap_or_default()
        .as_bytes(),
    );

    let bot_for_tools = bot_id.to_string();
    let conv_for_tools = conversation_id.to_string();
    let pid_for_tools = storage_pid.to_string();
    let verified_tool_calls = run_db(db, move |db| {
        db.list_verified_tool_call_ids_for_project_conv(
            &bot_for_tools,
            &conv_for_tools,
            &pid_for_tools,
        )
    })
    .await?;

    let mut check_refs = HashSet::new();
    let mut measurements_to_verify = Vec::new();
    for finding in resolved_report
        .findings
        .iter()
        .take(MAX_IMPROVEMENT_CANDIDATES_PER_REPORT)
    {
        for mid in &finding.measurement_ids {
            if let Some(m) = resolved_report.measurements.iter().find(|r| &r.id == mid) {
                measurements_to_verify.push(m.clone());
                for r in m
                    .before
                    .evidence_refs
                    .iter()
                    .chain(m.after.iter().flat_map(|a| a.evidence_refs.iter()))
                {
                    if is_safe_evidence_ref(r) {
                        check_refs.insert((finding.check.clone(), r.clone()));
                    }
                }
            }
        }
    }
    let commit_opt = resolved_report.commit.clone();
    let pid_for_refs = storage_pid.to_string();
    let bot_for_refs = bot_id.to_string();
    let conv_for_refs = conversation_id.to_string();
    let (verified_refs_by_check, verified_measurement_ids) = run_db(db, move |db| {
        let mut verified = HashSet::new();
        for (check_key, ref_id) in check_refs {
            if db.has_verified_project_evidence_ref_for_check(
                &pid_for_refs,
                &bot_for_refs,
                &conv_for_refs,
                &check_key,
                &ref_id,
                commit_opt.as_deref(),
            )? {
                verified.insert((check_key, ref_id));
            }
        }
        let mut verified_mids = HashSet::new();
        for m in measurements_to_verify {
            if db.verify_improvement_measurement_evidence(
                &pid_for_refs,
                &bot_for_refs,
                &conv_for_refs,
                &m,
                commit_opt.as_deref(),
            )? {
                verified_mids.insert(m.id);
            }
        }
        Ok((verified, verified_mids))
    })
    .await?;

    let path_owned = project_path.to_string();
    let current_head_sha =
        tokio::task::spawn_blocking(move || resolve_project_head_commit(&path_owned))
            .await
            .ok()
            .flatten();
    let candidates = build_candidates_from_report(BuildCandidatesInput {
        storage_pid,
        report: resolved_report,
        bot_id,
        proposal_turn_id,
        verified_tool_calls: &verified_tool_calls,
        verified_refs_by_check: &verified_refs_by_check,
        verified_measurement_ids: &verified_measurement_ids,
        current_head_sha: current_head_sha.as_deref(),
    });
    let evidence_digest = sha256_lower_hex(
        serde_json::to_string(&json!({
            "commit": resolved_report.commit,
            "candidates": candidates.iter().map(|c| &c.evidence_digest).collect::<Vec<_>>(),
        }))
        .unwrap_or_default()
        .as_bytes(),
    );
    let base_sha = resolved_report.commit.clone();
    let bot_owned = bot_id.to_string();
    let conv_owned = conversation_id.to_string();
    let cmid_owned = client_message_id.to_string();
    let sp = storage_pid.to_string();
    let src_kind = source_kind.to_string();
    let src_mid = source_message_id.map(ToString::to_string);
    let pt_owned = proposal_turn_id.map(ToString::to_string);

    let created = run_db(db, move |db| {
        db.create_improvement_report(CreateImprovementReportDbInput {
            project_id: &sp,
            bot_id: &bot_owned,
            conversation_id: &conv_owned,
            client_message_id: &cmid_owned,
            payload_sha256: &payload_sha256,
            status_code: ImprovementReportStatus::Ready,
            base_sha: base_sha.as_deref(),
            source_kind: &src_kind,
            source_message_id: src_mid.as_deref(),
            proposal_turn_id: pt_owned.as_deref(),
            report_json: &report_json,
            evidence_digest: &evidence_digest,
            message_content: &message_content,
            candidates: &candidates,
        })
    })
    .await?;
    let (report_id, revision, message_id) = match created {
        CreateImprovementReportDbOutcome::Created {
            report_id,
            revision,
            message_id,
        }
        | CreateImprovementReportDbOutcome::Replayed {
            report_id,
            revision,
            message_id,
        } => (report_id, revision, message_id),
    };
    sync_db_events_and_notify(db, realtime).await;
    Ok(CreateImprovementReportResponse {
        report_id,
        revision,
        message_id,
    })
}

pub struct RunProposalTurnInput<'a> {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub project_id: &'a str,
    pub bot_id: &'a str,
    pub conversation_id: &'a str,
    pub client_message_id: &'a str,
    pub prompt: &'a str,
}

pub async fn run_proposal_turn_for_report(
    input: RunProposalTurnInput<'_>,
) -> Result<(CreateImprovementReportResponse, String), DbError> {
    let RunProposalTurnInput {
        db,
        state,
        realtime,
        data_dir,
        project_id,
        bot_id,
        conversation_id,
        client_message_id,
        prompt,
    } = input;
    let pid_owned = project_id.to_string();
    let project_path = run_db(&db, move |db| {
        let project = db.get_project(&pid_owned)?;
        Ok(project.path)
    })
    .await?;
    let proposal_turn_id = format!(
        "propturn_{}",
        af_desk_db::write::new_uuid().replace('-', "")
    );
    let runner: Arc<dyn ImprovementProposalRunner> = {
        #[cfg(any(test, feature = "test-support"))]
        {
            state
                .test_improvement_proposal_runner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
                .unwrap_or_else(|| {
                    Arc::new(RealBotImprovementProposalRunner {
                        runtime: BotChatRuntime {
                            db: Arc::clone(&db),
                            state: Arc::clone(&state.bot),
                            realtime: Arc::clone(&realtime),
                            data_dir: data_dir.clone(),
                        },
                    })
                })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            Arc::new(RealBotImprovementProposalRunner {
                runtime: BotChatRuntime {
                    db: Arc::clone(&db),
                    state: Arc::clone(&state.bot),
                    realtime: Arc::clone(&realtime),
                    data_dir: data_dir.clone(),
                },
            })
        }
    };
    let result = runner
        .run_proposal(
            bot_id,
            project_id,
            conversation_id,
            &proposal_turn_id,
            prompt,
            PROPOSAL_TURN_TIMEOUT,
        )
        .await
        .map_err(|err| DbError::Conflict {
            code: "proposal_execution_failed",
            message: err,
        })?;
    if result.report.project_id != project_id {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "proposal report.projectId does not match target projectId".to_string(),
        });
    }
    let resp = persist_verified_report(PersistVerifiedReportInput {
        db: &db,
        realtime: &realtime,
        storage_pid: project_id,
        project_path: &project_path,
        bot_id,
        conversation_id,
        client_message_id,
        source_kind: "structured",
        source_message_id: None,
        proposal_turn_id: Some(&result.proposal_turn_id),
        resolved_report: &result.report,
    })
    .await?;
    Ok((resp, result.proposal_turn_id))
}

async fn handle_create_report(project_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Some(resp) = ensure_owner_write(ctx) {
        return resp;
    }
    let req: CreateImprovementReportRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("Invalid report request: {err}"),
            );
        }
    };
    if let Err(err) = req.validate() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("{}: {}", err.field, err.reason_code),
        );
    }
    if let Err((code, msg)) =
        inspect_string_clean_for_report(&req.client_message_id, "clientMessageId")
    {
        return ctx.err(StatusCode::BAD_REQUEST, code, &msg);
    }
    let (storage_pid, project_path) = match resolve_accessible_project_id(ctx, project_id).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let (resolved_report, source_kind, source_message_id, proposal_turn_id) = match &req.report {
        ImprovementReportSource::Structured(report) => {
            let mut normalized = (**report).clone();
            let sp = storage_pid.clone();
            let normalized = match run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let mut report_pid = normalized.project_id.clone();
                aliases.storage_id(&mut report_pid);
                if report_pid != sp {
                    return Ok(Err("report.projectId does not match route projectId"));
                }
                normalized.project_id = sp.clone();
                for m in &mut normalized.measurements {
                    let mut m_pid = m.project_id.clone();
                    aliases.storage_id(&mut m_pid);
                    if m_pid != sp {
                        return Ok(Err("measurement.projectId does not match route projectId"));
                    }
                    m.project_id = sp.clone();
                }
                Ok(Ok(normalized))
            })
            .await
            {
                Ok(Ok(r)) => r,
                Ok(Err(msg)) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg),
                Err(err) => return map_db_err(ctx, err),
            };
            (normalized, "structured", None, None)
        }
        ImprovementReportSource::MessageRef(msg_ref) => {
            let bot_id = req.bot_id.clone();
            let conv_id = req.conversation_id.clone();
            let mid = msg_ref.message_id.clone();
            let found = match run_db(ctx.db, move |db| {
                db.get_improvement_source_message(&bot_id, &conv_id, &mid)
            })
            .await
            {
                Ok(v) => v,
                Err(err) => return map_db_err(ctx, err),
            };
            let Some((role, linked_project_id, tool_events_json, _content)) = found else {
                return ctx.err(
                    StatusCode::NOT_FOUND,
                    "report_not_found",
                    "Referenced message not found",
                );
            };
            if linked_project_id.as_deref() != Some(storage_pid.as_str()) {
                return ctx.err(
                    StatusCode::NOT_FOUND,
                    "report_not_found",
                    "Referenced message does not belong to this project",
                );
            }
            if role != "assistant" {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Ordinary chat messages cannot be submitted as improvement reports",
                );
            }
            let Some((parsed, marker_proposal_turn_id)) =
                parse_report_from_message_events(tool_events_json.as_deref())
            else {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Referenced message does not contain a host-generated improvement report",
                );
            };
            (
                parsed,
                "message_ref",
                Some(msg_ref.message_id.clone()),
                marker_proposal_turn_id,
            )
        }
    };

    match persist_verified_report(PersistVerifiedReportInput {
        db: ctx.db,
        realtime: ctx.realtime,
        storage_pid: &storage_pid,
        project_path: &project_path,
        bot_id: &req.bot_id,
        conversation_id: &req.conversation_id,
        client_message_id: &req.client_message_id,
        source_kind,
        source_message_id: source_message_id.as_deref(),
        proposal_turn_id: proposal_turn_id.as_deref(),
        resolved_report: &resolved_report,
    })
    .await
    {
        Ok(body) => json_response_opts(StatusCode::CREATED, &body, ctx.csp_host, ctx.skip_csp),
        Err(err) => map_db_err(ctx, err),
    }
}

async fn handle_get_report(
    project_id: &str,
    report_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let (storage_pid, project_path) = match resolve_accessible_project_id(ctx, project_id).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let rid = report_id.to_string();
    let sp = storage_pid.clone();
    let (record, handoff_map) = match run_db(ctx.db, move |db| {
        let rec = db.get_improvement_report(&sp, &rid)?;
        let map = db.get_improvement_handoff_map(&rec.report_id, rec.revision)?;
        Ok((rec, map))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return map_db_err(ctx, err),
    };
    let report_valid = serde_json::from_str::<ImprovementReport>(&record.report_json)
        .is_ok_and(|parsed| parsed.validate("report").is_ok());
    let status_code = if report_valid {
        record.status_code
    } else {
        ImprovementReportStatus::Failed
    };
    let needs_head_check = status_code == ImprovementReportStatus::Ready
        && record
            .candidates
            .iter()
            .any(|c| c.check_scope == "coding" && c.verdict == RefutationVerdict::Proceed);
    let current_head_sha = if needs_head_check {
        let path_owned = project_path.clone();
        tokio::task::spawn_blocking(move || resolve_project_head_commit(&path_owned))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let candidates = if status_code == ImprovementReportStatus::Running {
        Vec::new()
    } else {
        record
            .candidates
            .into_iter()
            .map(|c| {
                let (verdict, reason_code) =
                    if c.verdict == RefutationVerdict::Proceed && c.check_scope == "coding" {
                        if c.base_sha.as_deref().is_none_or(|s| !is_full_commit_hex(s)) {
                            (
                                RefutationVerdict::NeedsCheck,
                                Some("missing_commit".to_string()),
                            )
                        } else if current_head_sha.is_none() {
                            (
                                RefutationVerdict::NeedsCheck,
                                Some("head_unreadable".to_string()),
                            )
                        } else if current_head_sha.as_deref() != c.base_sha.as_deref() {
                            (
                                RefutationVerdict::NeedsCheck,
                                Some("stale_base_sha".to_string()),
                            )
                        } else {
                            (c.verdict, c.reason_code)
                        }
                    } else {
                        (c.verdict, c.reason_code)
                    };
                let handoff = handoff_map.get(&c.candidate_id);
                ImprovementCandidateSummary {
                    id: c.candidate_id,
                    target: c.target,
                    task: c.task,
                    risk: c.risk,
                    measurement_ids: c.measurement_ids,
                    verdict,
                    reason_code,
                    approval_id: handoff.map(|h| h.approval_id.clone()),
                    handoff_status: handoff.map(|h| h.handoff_status.clone()),
                    handoff_ref: handoff.and_then(|h| h.handoff_ref.clone()),
                }
            })
            .collect()
    };
    let body = GetImprovementReportResponse {
        report_id: record.report_id,
        revision: record.revision,
        project_id: record.project_id,
        conversation_id: record.conversation_id,
        status_code,
        candidates,
        selected_candidate_id: record.selected_candidate_id,
    };
    with_no_store(json_response_opts(
        StatusCode::OK,
        &body,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

struct HostRefutationPreflight {
    expected_revision: u64,
    cand: ImprovementCandidateRecord,
    source_evidence_invalidated: bool,
    effective_base_sha: Option<String>,
    base_sha_drifted: bool,
    head_unreadable: bool,
    counter_evidence: Vec<String>,
    unchecked: Vec<String>,
    all_refs_verified: bool,
    stored_verified: bool,
}

async fn run_host_refutation_task(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    target: RefutationTaskTarget,
) {
    let preflight_db = Arc::clone(&db);
    let pf_pid = target.project_id.clone();
    let pf_rid = target.report_id.clone();
    let pf_cid = target.candidate_id.clone();
    let pf_turn = target.review_turn_id.clone();
    let pf_path = target.project_path.clone();
    let preflight_res = tokio::task::spawn_blocking(
        move || -> Result<Option<HostRefutationPreflight>, DbError> {
            let report = preflight_db.get_improvement_report(&pf_pid, &pf_rid)?;
            let Some(cand) = report
                .candidates
                .iter()
                .find(|c| c.candidate_id == pf_cid)
                .cloned()
            else {
                return Ok(None);
            };
            if cand.review_turn_id.as_deref() != Some(pf_turn.as_str())
                || cand.reason_code.as_deref() != Some("refutation_running")
            {
                return Ok(None);
            }
            let mut counter_evidence = Vec::new();
            let mut unchecked = Vec::new();
            let mut effective_base_sha = cand.base_sha.clone();
            let mut base_sha_drifted = false;
            let mut head_unreadable = false;

            if cand.check_scope == "coding" && cand.base_sha.is_some() {
                match resolve_project_head_commit(&pf_path) {
                    Some(head_sha) => {
                        if cand.base_sha.as_deref() != Some(head_sha.as_str()) {
                            effective_base_sha = Some(head_sha);
                            base_sha_drifted = true;
                        }
                    }
                    None => {
                        head_unreadable = true;
                        unchecked.push("head_unreadable".to_string());
                    }
                }
            }

            if let Ok(parsed_report) =
                serde_json::from_str::<ImprovementReport>(&report.report_json)
            {
                for mid in &cand.measurement_ids {
                    if let Some(record) = parsed_report.measurements.iter().find(|m| &m.id == mid) {
                        if let Some(after) = &record.after {
                            let regressed = if record.lower_is_better {
                                after.value > record.before.value
                            } else {
                                after.value < record.before.value
                            };
                            if regressed {
                                counter_evidence.push(format!(
                                    "measurement {mid} regressed from {} to {}",
                                    record.before.value, after.value
                                ));
                            }
                        }
                        if !record.unverified_scope.is_empty() {
                            unchecked.push(format!(
                                "unverified scope on {mid}: {}",
                                record.unverified_scope.join(",")
                            ));
                        }
                    } else {
                        unchecked.push(format!("missing measurement {mid}"));
                    }
                }
            } else {
                unchecked.push("invalid_report_json".to_string());
            }

            let all_refs_safe = !cand.evidence_refs.is_empty()
                && cand.evidence_refs.iter().all(|r| is_safe_evidence_ref(r));
            let mut all_refs_verified = all_refs_safe;
            if all_refs_verified {
                for ev_ref in &cand.evidence_refs {
                    let ok = preflight_db.has_verified_project_evidence_ref_for_check(
                        &pf_pid,
                        &report.bot_id,
                        &report.conversation_id,
                        &cand.check_key,
                        ev_ref,
                        cand.base_sha.as_deref(),
                    )?;
                    if !ok {
                        all_refs_verified = false;
                        break;
                    }
                }
            }
            if all_refs_verified
                && let Ok(parsed_report) =
                    serde_json::from_str::<ImprovementReport>(&report.report_json)
            {
                let mut measurements_ok = !cand.measurement_ids.is_empty();
                let mut meas_records = Vec::new();
                for mid in &cand.measurement_ids {
                    let Some(m) = parsed_report.measurements.iter().find(|r| &r.id == mid) else {
                        measurements_ok = false;
                        break;
                    };
                    meas_records.push(m);
                    if m.check != cand.check_key
                        || m.target != cand.target
                        || !preflight_db.verify_improvement_measurement_evidence(
                            &pf_pid,
                            &report.bot_id,
                            &report.conversation_id,
                            m,
                            cand.base_sha.as_deref(),
                        )?
                    {
                        measurements_ok = false;
                        break;
                    }
                }
                let digest_ok = parsed_report
                    .findings
                    .iter()
                    .find(|f| {
                        f.check == cand.check_key
                            && f.target == cand.target
                            && f.measurement_ids == cand.measurement_ids
                    })
                    .is_some_and(|finding| {
                        let verified_refs: Vec<String> = cand
                            .verified_evidence
                            .get("verifiedRefs")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .map(ToString::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let payload = canonical_candidate_evidence_payload(
                            &pf_pid,
                            finding,
                            parsed_report.commit.as_deref(),
                            &cand.measurement_ids,
                            &cand.evidence_refs,
                            &verified_refs,
                            &meas_records,
                        );
                        sha256_lower_hex(payload.as_bytes()) == cand.evidence_digest
                    });
                if !measurements_ok || !digest_ok {
                    all_refs_verified = false;
                }
            } else {
                all_refs_verified = false;
            }
            let stored_verified = cand
                .verified_evidence
                .get("verified")
                .and_then(Value::as_bool)
                == Some(true);

            Ok(Some(HostRefutationPreflight {
                expected_revision: report.revision,
                cand,
                source_evidence_invalidated: report.source_evidence_invalidated,
                effective_base_sha,
                base_sha_drifted,
                head_unreadable,
                counter_evidence,
                unchecked,
                all_refs_verified,
                stored_verified,
            }))
        },
    )
    .await;

    let preflight = match preflight_res {
        Ok(Ok(Some(pf))) => pf,
        Ok(Ok(None)) => return,
        Ok(Err(err)) => {
            recover_refutation_failure(
                &db,
                &realtime,
                &target,
                "reviewer_execution_failed",
                &format!("host preflight DB error: {err}"),
            )
            .await;
            return;
        }
        Err(join_err) => {
            recover_refutation_failure(
                &db,
                &realtime,
                &target,
                "reviewer_execution_failed",
                &format!("host preflight task panicked: {join_err}"),
            )
            .await;
            return;
        }
    };

    let prompt = build_reviewer_prompt(
        &target.project_id,
        &preflight.cand,
        preflight.all_refs_verified && preflight.stored_verified,
        &preflight.counter_evidence,
        &preflight.unchecked,
    );
    let runner: Arc<dyn ImprovementReviewerRunner> = {
        #[cfg(any(test, feature = "test-support"))]
        {
            state
                .test_improvement_reviewer_runner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
                .unwrap_or_else(|| {
                    Arc::new(RealBotImprovementReviewerRunner {
                        runtime: BotChatRuntime {
                            db: Arc::clone(&db),
                            state: Arc::clone(&state.bot),
                            realtime: Arc::clone(&realtime),
                            data_dir: data_dir.clone(),
                        },
                    })
                })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            Arc::new(RealBotImprovementReviewerRunner {
                runtime: BotChatRuntime {
                    db: Arc::clone(&db),
                    state: Arc::clone(&state.bot),
                    realtime: Arc::clone(&realtime),
                    data_dir: data_dir.clone(),
                },
            })
        }
    };

    let reviewer_verdict = match runner
        .run_review(
            &target.project_id,
            &target.reviewer_id,
            &target.review_turn_id,
            &prompt,
            REVIEWER_TURN_TIMEOUT,
        )
        .await
    {
        Ok(verdict) => verdict,
        Err(err) => {
            recover_refutation_failure(&db, &realtime, &target, "reviewer_execution_failed", &err)
                .await;
            return;
        }
    };

    let required_checks = required_refutation_checks(&preflight.cand.check_scope);
    let missing_required_checks: Vec<String> = required_checks
        .iter()
        .filter(|req| !reviewer_verdict.checks.iter().any(|c| c == *req))
        .map(|s| (*s).to_string())
        .collect();
    let expected_ref_set: HashSet<&str> = preflight
        .cand
        .evidence_refs
        .iter()
        .map(String::as_str)
        .collect();
    let reviewer_ref_set: HashSet<&str> = reviewer_verdict
        .evidence_refs
        .iter()
        .map(String::as_str)
        .collect();
    let reviewer_refs_valid = !expected_ref_set.is_empty() && reviewer_ref_set == expected_ref_set;

    let mut counter_evidence = preflight.counter_evidence;
    merge_unique_strings(&mut counter_evidence, reviewer_verdict.counter_evidence);
    let mut unchecked = preflight.unchecked;
    merge_unique_strings(&mut unchecked, reviewer_verdict.unchecked);
    if reviewer_verdict.verdict == RefutationVerdict::Proceed {
        if !missing_required_checks.is_empty() {
            merge_unique_strings(
                &mut unchecked,
                vec![format!(
                    "missing_required_checks:{}",
                    missing_required_checks.join(",")
                )],
            );
        }
        if !reviewer_refs_valid {
            merge_unique_strings(
                &mut unchecked,
                vec!["reviewer_evidence_refs_mismatch".to_string()],
            );
        }
    }

    let mut effective_base_sha = preflight.effective_base_sha;
    let mut base_sha_drifted = preflight.base_sha_drifted;
    let mut head_unreadable = preflight.head_unreadable;
    let missing_commit = preflight.cand.check_scope == "coding"
        && preflight
            .cand
            .base_sha
            .as_deref()
            .is_none_or(|s| !is_full_commit_hex(s));
    if preflight.cand.check_scope == "coding" && preflight.cand.base_sha.is_some() {
        let post_path = target.project_path.clone();
        let post_head =
            tokio::task::spawn_blocking(move || resolve_project_head_commit(&post_path))
                .await
                .ok()
                .flatten();
        match post_head {
            Some(head_after) => {
                if preflight.cand.base_sha.as_deref() != Some(head_after.as_str()) {
                    effective_base_sha = Some(head_after);
                    base_sha_drifted = true;
                }
            }
            None => {
                head_unreadable = true;
                merge_unique_strings(&mut unchecked, vec!["head_unreadable".to_string()]);
            }
        }
    }

    let host_verified = preflight.all_refs_verified && preflight.stored_verified;
    let reviewer_checks_complete = missing_required_checks.is_empty() && reviewer_refs_valid;
    let combined_verdict = if preflight.source_evidence_invalidated
        || head_unreadable
        || base_sha_drifted
        || missing_commit
    {
        RefutationVerdict::NeedsCheck
    } else if !counter_evidence.is_empty() || reviewer_verdict.verdict == RefutationVerdict::Keep {
        RefutationVerdict::Keep
    } else if reviewer_verdict.verdict == RefutationVerdict::NeedsCheck
        || !host_verified
        || !reviewer_checks_complete
        || !unchecked.is_empty()
    {
        RefutationVerdict::NeedsCheck
    } else {
        RefutationVerdict::Proceed
    };

    let outcome = HostRefutationOutcome {
        report_id: target.report_id.clone(),
        candidate_id: target.candidate_id.clone(),
        expected_revision: preflight.expected_revision,
        base_sha: effective_base_sha,
        evidence_digest: preflight.cand.evidence_digest,
        proposer_id: preflight.cand.proposer_id,
        reviewer_id: target.reviewer_id.clone(),
        review_turn_id: target.review_turn_id.clone(),
        checks: reviewer_verdict.checks,
        evidence_refs: reviewer_verdict.evidence_refs,
        counter_evidence,
        unchecked,
        verdict: combined_verdict,
    };

    let apply_db = Arc::clone(&db);
    let apply_pid = target.project_id.clone();
    let apply_res = tokio::task::spawn_blocking(move || {
        apply_verified_refutation_outcome(&apply_db, &apply_pid, &outcome, host_verified)
    })
    .await;
    match apply_res {
        Ok(Ok(_)) => sync_db_events_and_notify(&db, &realtime).await,
        Ok(Err(err)) => {
            recover_refutation_failure(
                &db,
                &realtime,
                &target,
                "reviewer_execution_failed",
                &format!("apply refutation result failed: {err}"),
            )
            .await;
        }
        Err(join_err) => {
            recover_refutation_failure(
                &db,
                &realtime,
                &target,
                "reviewer_execution_failed",
                &format!("apply refutation task panicked: {join_err}"),
            )
            .await;
        }
    }
}

async fn handle_refute_candidate(
    project_id: &str,
    report_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = ensure_owner_write(ctx) {
        return resp;
    }
    let req: RefuteImprovementCandidateRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("Invalid refute request: {err}"),
            );
        }
    };
    if let Err(err) = req.validate() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("{}: {}", err.field, err.reason_code),
        );
    }
    if let Err((code, msg)) =
        inspect_string_clean_for_report(&req.client_message_id, "clientMessageId")
    {
        return ctx.err(StatusCode::BAD_REQUEST, code, &msg);
    }
    let (storage_pid, project_path) = match resolve_accessible_project_id(ctx, project_id).await {
        Ok(pair) => pair,
        Err(resp) => return *resp,
    };
    let sp = storage_pid.clone();
    let rid = report_id.to_string();
    let cid = req.candidate_id.clone();
    let cmid = req.client_message_id.clone();
    let exp_rev = req.expected_revision;
    let outcome = run_db(ctx.db, move |db| {
        db.start_improvement_refutation(StartRefutationDbInput {
            project_id: &sp,
            report_id: &rid,
            candidate_id: &cid,
            expected_revision: exp_rev,
            client_message_id: &cmid,
            preferred_reviewer_id: None,
        })
    })
    .await;
    match outcome {
        Ok(StartRefutationDbOutcome::Started {
            report_id,
            candidate_id,
            review_turn_id,
            reviewer_id,
        }) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let db = Arc::clone(ctx.db);
            let state = Arc::clone(ctx.state);
            let realtime = Arc::clone(ctx.realtime);
            let data_dir = ctx.data_dir.to_path_buf();
            let target = RefutationTaskTarget {
                project_id: storage_pid,
                project_path,
                report_id: report_id.clone(),
                candidate_id: candidate_id.clone(),
                review_turn_id: review_turn_id.clone(),
                reviewer_id,
            };
            tokio::spawn(async move {
                run_host_refutation_task(db, state, realtime, data_dir, target).await;
            });
            let body = RefuteImprovementCandidateResponse {
                report_id,
                candidate_id,
                review_turn_id,
            };
            json_response_opts(StatusCode::ACCEPTED, &body, ctx.csp_host, ctx.skip_csp)
        }
        Ok(StartRefutationDbOutcome::Replayed {
            report_id,
            candidate_id,
            review_turn_id,
        }) => {
            let body = RefuteImprovementCandidateResponse {
                report_id,
                candidate_id,
                review_turn_id,
            };
            json_response_opts(StatusCode::ACCEPTED, &body, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => map_db_err(ctx, err),
    }
}

pub fn apply_verified_refutation_outcome(
    db: &DeskDb,
    project_id: &str,
    outcome: &HostRefutationOutcome,
    evidence_verified: bool,
) -> Result<ImprovementCandidateRecord, DbError> {
    let report = db.get_improvement_report(project_id, &outcome.report_id)?;
    let mut db_refs_verified = false;
    if let Some(cand) = report
        .candidates
        .iter()
        .find(|c| c.candidate_id == outcome.candidate_id)
    {
        let cand_refs_safe = !cand.evidence_refs.is_empty()
            && cand.evidence_refs.iter().all(|r| is_safe_evidence_ref(r));
        if cand_refs_safe
            && cand
                .verified_evidence
                .get("verified")
                .and_then(Value::as_bool)
                == Some(true)
        {
            db_refs_verified = true;
            for ev_ref in &cand.evidence_refs {
                if !db.has_verified_project_evidence_ref_for_check(
                    project_id,
                    &report.bot_id,
                    &report.conversation_id,
                    &cand.check_key,
                    ev_ref,
                    cand.base_sha.as_deref(),
                )? {
                    db_refs_verified = false;
                    break;
                }
            }
        }
    }
    db.apply_host_refutation_result(ApplyHostRefutationDbInput {
        project_id,
        report_id: &outcome.report_id,
        candidate_id: &outcome.candidate_id,
        expected_revision: outcome.expected_revision,
        base_sha: outcome.base_sha.as_deref(),
        evidence_digest: &outcome.evidence_digest,
        proposer_id: &outcome.proposer_id,
        reviewer_id: &outcome.reviewer_id,
        review_turn_id: &outcome.review_turn_id,
        checks: &outcome.checks,
        evidence_refs: &outcome.evidence_refs,
        counter_evidence: &outcome.counter_evidence,
        unchecked: &outcome.unchecked,
        verdict_raw: outcome.verdict.as_str(),
        evidence_verified: evidence_verified && db_refs_verified,
    })
}

async fn handle_select_candidate(
    project_id: &str,
    report_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = ensure_owner_write(ctx) {
        return with_no_store(resp);
    }
    let req: SelectImprovementCandidateRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return with_no_store(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("Invalid select request: {err}"),
            ));
        }
    };
    if let Err(err) = req.validate() {
        return with_no_store(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            &format!("{}: {}", err.field, err.reason_code),
        ));
    }
    if let Err((code, msg)) =
        inspect_string_clean_for_report(&req.client_message_id, "clientMessageId")
    {
        return with_no_store(ctx.err(StatusCode::BAD_REQUEST, code, &msg));
    }
    let (storage_pid, public_pid, project_path) =
        match resolve_accessible_project_with_public_id(ctx, project_id).await {
            Ok(triple) => triple,
            Err(resp) => return *resp,
        };
    let path_for_head = project_path.clone();
    let live_head =
        tokio::task::spawn_blocking(move || resolve_project_head_commit(&path_for_head))
            .await
            .ok()
            .flatten();
    let head_readable = live_head.is_some();
    let sp = storage_pid.clone();
    let pp = public_pid.clone();
    let rid = report_id.to_string();
    let cid = req.candidate_id.clone();
    let cmid = req.client_message_id.clone();
    let exp_rev = req.expected_revision;
    let outcome = run_db(ctx.db, move |db| {
        db.select_improvement_candidate(SelectImprovementCandidateDbInput {
            project_id: &sp,
            public_project_id: &pp,
            report_id: &rid,
            candidate_id: &cid,
            expected_revision: exp_rev,
            client_message_id: &cmid,
            head_sha: live_head.as_deref(),
            head_readable,
        })
    })
    .await;
    match outcome {
        Ok(SelectImprovementCandidateDbOutcome::Selected {
            report_id,
            candidate_id,
            approval_id,
            policy_epoch,
            payload_sha256,
        }) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let body = SelectImprovementCandidateResponse {
                report_id,
                candidate_id,
                approval_id,
                policy_epoch,
                payload_sha256,
            };
            with_no_store(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Ok(SelectImprovementCandidateDbOutcome::Replayed {
            report_id,
            candidate_id,
            approval_id,
            policy_epoch,
            payload_sha256,
        }) => {
            let body = SelectImprovementCandidateResponse {
                report_id,
                candidate_id,
                approval_id,
                policy_epoch,
                payload_sha256,
            };
            with_no_store(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Err(err) => map_db_err(ctx, err),
    }
}

pub(crate) fn guard_improvement_direct_approve(
    db: &DeskDb,
    bot_id: &str,
    approval_id: &str,
    approver_is_owner: bool,
) -> Result<(), DbError> {
    let found = match db.lookup_improvement_selection_by_approval(bot_id, approval_id) {
        Ok(opt) => opt,
        Err(DbError::Conflict {
            code: "approval_bot_mismatch",
            ..
        }) => {
            if !approver_is_owner {
                return Err(DbError::Forbidden {
                    code: "owner_required",
                    message: "Only the local owner can decide improvement approvals.".to_string(),
                });
            }
            return Err(DbError::NotFound {
                code: "approval_not_found",
                message: "Approval not found".to_string(),
            });
        }
        Err(err) => return Err(err),
    };
    if found.is_none() {
        return Ok(());
    }
    if !approver_is_owner {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "Only the local owner can decide improvement approvals.".to_string(),
        });
    }
    Err(DbError::Conflict {
        code: "improvement_requires_execute",
        message: "Improvement approvals must be decided via /execute.".to_string(),
    })
}

pub(crate) struct ImprovementExecuteRequest<'a> {
    pub(crate) bot_id: &'a str,
    pub(crate) approval_id: &'a str,
    pub(crate) decision: Option<&'a str>,
    pub(crate) run_id: Option<&'a str>,
    pub(crate) step_id: Option<&'a str>,
    pub(crate) expected_sha: Option<&'a str>,
    pub(crate) expected_epoch: Option<i64>,
    pub(crate) channel: Option<&'a str>,
    pub(crate) actor: &'a str,
    pub(crate) approver_is_owner: bool,
}

fn safe_slug_for_improvement(report_id: &str, candidate_id: &str) -> String {
    let raw = format!("impr-{report_id}-{candidate_id}");
    let mut out = String::with_capacity(raw.len().min(48));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "impr-change".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) async fn try_handle_improvement_execute(
    req: ImprovementExecuteRequest<'_>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let bid_lookup = req.bot_id.to_string();
    let aid_lookup = req.approval_id.trim().to_string();
    let sel = match run_db(ctx.db, move |db| {
        db.lookup_improvement_selection_by_approval(&bid_lookup, &aid_lookup)
    })
    .await
    {
        Ok(Some(sel)) => sel,
        Ok(None) => return None,
        Err(DbError::Conflict {
            code: "approval_bot_mismatch",
            ..
        }) => {
            return Some(with_no_store(ctx.err(
                StatusCode::NOT_FOUND,
                "approval_not_found",
                "Approval not found",
            )));
        }
        Err(err) => {
            if !req.approver_is_owner {
                return Some(with_no_store(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the local owner can decide improvement approvals.",
                )));
            }
            return Some(with_no_store(db_error_response(err, &b1)));
        }
    };
    if !req.approver_is_owner {
        return Some(with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the local owner can decide improvement approvals.",
        )));
    }
    if req
        .channel
        .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
    {
        return Some(with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "email_approval_channel_forbidden",
            "Approvals over email channel are forbidden",
        )));
    }
    let Some(decision) = req.decision.filter(|d| matches!(*d, "approve" | "deny")) else {
        return Some(with_no_store(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "decision ('approve' or 'deny') is required for improvement approvals",
        )));
    };
    let (Some(expected_sha), Some(expected_epoch)) = (
        req.expected_sha.map(str::trim).filter(|s| !s.is_empty()),
        req.expected_epoch,
    ) else {
        return Some(with_no_store(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "expectedPayloadSha256 and expectedPolicyEpoch are required for improvement approvals",
        )));
    };
    if let Some(rid) = req.run_id
        && rid != sel.run_id
    {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "approval_binding_mismatch",
            "runId does not match improvement approval binding",
        )));
    }
    if let Some(sid) = req.step_id
        && sid != sel.step_id
    {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "approval_binding_mismatch",
            "stepId does not match improvement approval binding",
        )));
    }
    if decision == "deny" {
        let bid = req.bot_id.to_string();
        let aid = req.approval_id.trim().to_string();
        let sha = expected_sha.to_string();
        let actor = req.actor.to_string();
        let res = run_db(ctx.db, move |db| {
            db.deny_improvement_approval(DenyImprovementApprovalDbInput {
                bot_id: &bid,
                approval_id: &aid,
                expected_payload_sha256: &sha,
                expected_policy_epoch: expected_epoch,
                actor: &actor,
            })
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                with_no_store(json_response_opts(
                    StatusCode::OK,
                    &v,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Err(err) => map_db_err(ctx, err),
        });
    }

    let handoff_probe = crate::capability::ProbeCtx::default();
    #[cfg(any(test, feature = "test-support"))]
    let handoff_probe = if let Some(handoff_state) = *ctx
        .state
        .test_project_improvement_handoff_state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
    {
        handoff_probe.with_project_improvement_handoff_state(handoff_state)
    } else {
        handoff_probe
    };
    if let crate::capability::State::Unavailable(reason) = crate::capability::capability_state(
        crate::capability::Capability::BotsProjectImprovementHandoff,
        &handoff_probe,
    ) {
        return Some(with_no_store(crate::capability::unavailable_response(
            crate::capability::Capability::BotsProjectImprovementHandoff,
            reason,
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let host_mode = ctx.host_state.current_mode();
    let bot_paused_check = sel.bot_id.clone();
    let project_paused_check = sel.project_id.clone();
    let stop_check = run_db(ctx.db, move |db| {
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bot_paused_check);
        let project_paused =
            crate::policy_shadow::is_project_scope_paused(db, &project_paused_check);
        Ok(crate::policy_shadow::enforce_stop_policy(
            db,
            host_mode,
            bot_paused,
            project_paused,
        ))
    })
    .await;
    match stop_check {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => {
            return Some(with_no_store(
                crate::policy_shadow::stop_deny_http_response(reason, ctx.csp_host, ctx.skip_csp),
            ));
        }
        Err(err) => return Some(with_no_store(db_error_response(err, &b1))),
    }

    if sel.action_class != "af_delegate" {
        let bid = req.bot_id.to_string();
        let aid = req.approval_id.trim().to_string();
        let pid = sel.project_id.clone();
        let rid = sel.run_id.clone();
        let sid = sel.step_id.clone();
        let sha = expected_sha.to_string();
        let actor = req.actor.to_string();
        let draft_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            db.execute_general_improvement_approval(ExecuteGeneralImprovementApprovalDbInput {
                bot_id: &bid,
                approval_id: &aid,
                expected_project_id: &pid,
                expected_run_id: &rid,
                expected_step_id: &sid,
                expected_payload_sha256: &sha,
                expected_policy_epoch: expected_epoch,
                actor: &actor,
                draft_dir: Some(&draft_dir),
            })
        })
        .await;
        return Some(match res {
            Ok(v) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                with_no_store(json_response_opts(
                    StatusCode::OK,
                    &v,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Err(err) => map_db_err(ctx, err),
        });
    }

    if sel.payload_sha256 != expected_sha || sel.policy_epoch != expected_epoch {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "approval_binding_mismatch",
            "expectedPayloadSha256 or expectedPolicyEpoch does not match improvement approval",
        )));
    }
    if sel.handoff_status == "submitted"
        || (sel.handoff_status == "pending" && sel.delegation_id.is_some())
    {
        if let Some(ref existing_did) = sel.delegation_id {
            let did_lookup = existing_did.clone();
            let existing = run_db(ctx.db, move |db| db.get_af_delegation(&did_lookup)).await;
            if let Ok(rec) = existing
                && rec.bot_id == sel.bot_id
                && rec.run_id == sel.run_id
                && rec.step_id == sel.step_id
                && (sel.handoff_status == "submitted" || rec.af_run_id.is_some())
            {
                if sel.handoff_status != "submitted" {
                    let aid_repair = sel.approval_id.clone();
                    let did_repair = rec.delegation_id.clone();
                    if let Err(err) = run_db(ctx.db, move |db| {
                        db.mark_improvement_selection_handoff(
                            &aid_repair,
                            "submitted",
                            Some(&did_repair),
                            Some(&did_repair),
                        )
                    })
                    .await
                    {
                        return Some(with_no_store(db_error_response(err, &b1)));
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                }
                return Some(with_no_store(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "status": "submitted",
                        "approvalId": sel.approval_id,
                        "delegationId": rec.delegation_id,
                        "afRunId": rec.af_run_id,
                        "handoffRef": rec.delegation_id,
                        "idempotentReplay": true,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        }
        if sel.handoff_status != "pending" {
            return Some(with_no_store(ctx.err(
                StatusCode::CONFLICT,
                "approval_already_consumed",
                "Improvement approval has already been settled",
            )));
        }
    } else if sel.handoff_status != "pending" {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "approval_already_consumed",
            "Improvement approval has already been settled",
        )));
    }
    let bid_policy = sel.bot_id.clone();
    let pid_policy = sel.project_id.clone();
    let policy_decision = match run_db(ctx.db, move |db| {
        db.evaluate_af_delegation_policy(&bid_policy, &pid_policy, false, None)
    })
    .await
    {
        Ok(decision) => decision,
        Err(err) => return Some(with_no_store(db_error_response(err, &b1))),
    };
    if policy_decision.effect == af_desk_db::bot_policy::DecisionEffect::Deny {
        return Some(with_no_store(
            crate::routes_batch3::bots_platform::delegation_policy_denied(
                ctx,
                &sel.bot_id,
                &policy_decision.reason_code,
            ),
        ));
    }
    let pid_load = sel.project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_load)).await {
        Ok(p) => p,
        Err(_) => {
            return Some(with_no_store(ctx.err(
                StatusCode::CONFLICT,
                "stale_report",
                "Target project for improvement delegation is no longer available",
            )));
        }
    };
    if project.project_mode != af_desk_db::models::ProjectMode::Coding {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "stale_report",
            "Target project mode is no longer coding",
        )));
    }
    let path_for_check = PathBuf::from(&project.path);
    let path_for_head = project.path.clone();
    let (is_git, live_head) = tokio::task::spawn_blocking(move || {
        (
            is_real_git_repo(&path_for_check),
            resolve_project_head_commit(&path_for_head),
        )
    })
    .await
    .unwrap_or((false, None));
    if !is_git {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "stale_report",
            "Target project is no longer a Git repository",
        )));
    }
    if sel.base_sha.is_none() || live_head.as_deref() != sel.base_sha.as_deref() {
        return Some(with_no_store(ctx.err(
            StatusCode::CONFLICT,
            "stale_report",
            "Repository HEAD commit no longer matches candidate baseSha",
        )));
    }
    let slug = safe_slug_for_improvement(&sel.report_id, &sel.candidate_id);
    let outcome = start_af_delegation(
        ctx.db,
        ctx.realtime,
        ctx.data_dir,
        AfDelegationParams {
            origin: DelegationOrigin::Bot {
                bot_id: sel.bot_id.clone(),
                conversation_id: Some(sel.conversation_id.clone()),
            },
            project: Some(project),
            title: format!("Improvement {}: {}", sel.report_id, sel.candidate_id),
            task: sel.task.clone(),
            branch_name: slug,
            provider: None,
            composition: None,
            model: None,
            effort: None,
            managed: false,
            taint: true,
            approval_binding: Some(AfDelegationApprovalBinding {
                approval_id: sel.approval_id.clone(),
                actor: req.actor.to_string(),
                run_id: sel.run_id.clone(),
                step_id: sel.step_id.clone(),
                payload_sha256: sel.payload_sha256.clone(),
                policy_epoch: sel.policy_epoch,
                allow_pending_improvement: true,
                expected_head_sha: live_head,
            }),
            target_paths: None,
        },
        ctx.state.subscribe_shutdown(),
    )
    .await;
    match outcome {
        AfDelegationOutcome::Delegated {
            delegation_id,
            af_run_id,
            project_path,
            ..
        } => {
            ctx.state.notify_af_start(Some(&project_path), None);
            let aid_mark = sel.approval_id.clone();
            let del_mark = delegation_id.clone();
            if let Err(err) = run_db(ctx.db, move |db| {
                db.mark_improvement_selection_handoff(
                    &aid_mark,
                    "submitted",
                    Some(&del_mark),
                    Some(&del_mark),
                )
            })
            .await
            {
                return Some(with_no_store(db_error_response(err, &b1)));
            }
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            Some(with_no_store(json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "status": "submitted",
                    "approvalId": sel.approval_id,
                    "delegationId": delegation_id,
                    "afRunId": af_run_id,
                    "handoffRef": delegation_id,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )))
        }
        AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code,
            reason,
            ..
        } => {
            let status = match fallback_reason_code {
                "report_only" => StatusCode::FORBIDDEN,
                "general_project_delegation_forbidden" => StatusCode::BAD_REQUEST,
                "outside_code_scope"
                | "scope_paths_required"
                | "mixed_scope_unenforceable"
                | "invalid_project_mode"
                | "path_escape"
                | "estop_active" => StatusCode::FORBIDDEN,
                "af_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::CONFLICT,
            };
            Some(with_no_store(ctx.err(
                status,
                fallback_reason_code,
                &reason,
            )))
        }
    }
}

pub async fn handle_reports_route(
    method: &Method,
    pid: &str,
    sub: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if sub != "/reports" && !sub.starts_with("/reports/") {
        return None;
    }
    let settings = read_self_improvement_settings(&read_settings_json(ctx.data_dir));
    if !settings.enabled {
        let cap = if sub.ends_with("/select") {
            CapabilityId::BotsProjectImprovementHandoff
        } else {
            CapabilityId::BotsProjectImprovement
        };
        return Some(with_no_store(report_capability_unavailable(ctx, cap)));
    }
    if sub == "/reports" {
        if *method == Method::POST {
            return Some(with_no_store(handle_create_report(pid, ctx).await));
        }
        return Some(method_not_allowed(ctx, "POST"));
    }
    let tail = sub.strip_prefix("/reports/")?;
    if let Some(report_id) = tail.strip_suffix("/select")
        && !report_id.is_empty()
        && !report_id.contains('/')
    {
        if *method == Method::POST {
            return Some(with_no_store(
                handle_select_candidate(pid, report_id, ctx).await,
            ));
        }
        return Some(method_not_allowed(ctx, "POST"));
    }
    if let Some(report_id) = tail.strip_suffix("/refute")
        && !report_id.is_empty()
        && !report_id.contains('/')
    {
        if *method == Method::POST {
            return Some(with_no_store(
                handle_refute_candidate(pid, report_id, ctx).await,
            ));
        }
        return Some(method_not_allowed(ctx, "POST"));
    }
    if !tail.is_empty() && !tail.contains('/') {
        if matches!(*method, Method::GET | Method::HEAD) {
            return Some(with_no_store(handle_get_report(pid, tail, ctx).await));
        }
        return Some(method_not_allowed(ctx, "GET, HEAD"));
    }
    None
}
