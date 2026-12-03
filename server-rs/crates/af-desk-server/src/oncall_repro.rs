use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use af_redact::{
    inspect_text_clean, redact_sensitive_text_untruncated, redact_url_value, sha256_hex,
    sha256_short_hex,
};
use bytes::Bytes;
use chrono::Utc;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;
use url::Url;
use uuid::Uuid;

use crate::boot_hold::boot_hold_response;
use crate::config::HostMode;
use crate::routes_batch1::parse_query_map;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const ONCALL_REPRO_SCHEMA_VERSION: &str = "oncall-repro/1";
pub const HILL_CLIMB_SUMMARY_SCHEMA_VERSION: &str = "hill-climb-summary/1";
pub const MAX_INCIDENT_TEXT_BYTES: usize = 32 * 1024;
pub const MAX_REPRO_STEPS: usize = 12;
pub const MAX_REPRO_RUNS_STORED: usize = 100;
pub const MAX_HILL_CLIMB_RUNS: usize = 50;
pub const MAX_HILL_ROUNDS_CAP: u32 = 3;
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

const DEFAULT_BASELINE_REF: &str = "HEAD~1";
const DEFAULT_TARGET_REF: &str = "main";
const MAX_GIT_REF_LEN: usize = 64;
const MAX_TITLE_CHARS: usize = 200;
const MAX_SUMMARY_CHARS: usize = 4_000;
const MAX_REASON_CHARS: usize = 500;
const MAX_SELECTORS: usize = 16;
const MAX_ROUTES: usize = 12;
const MAX_SIGNALS_PER_KIND: usize = 12;
const MAX_HILL_CLIMB_FILE_BYTES: u64 = 512 * 1024;
const ONCALL_SUBDIR: &str = "oncall-repro";
const REPRO_RUNS_FILE: &str = "runs.json";
const SKILL_EVAL_SUBDIR: &str = "skill-eval-loop";
const SKILL_EVAL_RUNS_SUBDIR: &str = "runs";
const SKILL_EVAL_LEDGER_FILE: &str = "rounds-ledger.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproSurface {
    Web,
    Gpui,
    Ios,
    Android,
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentSeverity {
    Critical,
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproApprovalStatus {
    AwaitingOwnerApproval,
    ApprovedForSandbox,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedIncidentSignals {
    pub http_statuses: Vec<u16>,
    pub error_classes: Vec<String>,
    pub routes: Vec<String>,
    pub selectors: Vec<String>,
    pub candidate_refs: Vec<String>,
    pub feature_map_journeys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproStepSpec {
    pub step_index: usize,
    pub id: String,
    pub title: String,
    pub tool: String,
    pub target_ref: Option<String>,
    pub action_summary: String,
    pub read_only: bool,
    pub requires_approval: bool,
    pub max_duration_sec: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproEvidenceReceipt {
    pub spec_sha256: String,
    pub redaction_applied: bool,
    pub redacted_field_count: usize,
    pub paid_llm_calls: u32,
    pub auto_mutate: bool,
    pub not_af_run_done: bool,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproPlan {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub title: String,
    pub incident_summary: String,
    pub surface: ReproSurface,
    pub severity: IncidentSeverity,
    pub baseline_ref: String,
    pub target_ref: String,
    pub affected_route: Option<String>,
    pub target_url: Option<String>,
    pub execution_mode: String,
    pub approval_status: ReproApprovalStatus,
    pub decision_actor: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<String>,
    pub signals: ParsedIncidentSignals,
    pub steps: Vec<ReproStepSpec>,
    pub evidence_receipt: ReproEvidenceReceipt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproRunsResponse {
    pub schema_version: String,
    pub generated_at: String,
    pub total: usize,
    pub awaiting_approval: usize,
    pub approved: usize,
    pub rejected: usize,
    pub runs: Vec<OncallReproPlan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRoundSummary {
    pub round_number: u32,
    pub candidate_label: String,
    pub incumbent_score: f64,
    pub candidate_score: f64,
    pub score_delta: f64,
    pub accepted: bool,
    pub reason: String,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunSummary {
    pub run_id: String,
    pub skill_id: String,
    pub skill_version: String,
    pub verdict: String,
    pub baseline_score: f64,
    pub best_score: f64,
    pub skill_lift: f64,
    pub rounds_executed: u32,
    pub max_rounds: u32,
    pub hard_max_rounds_cap: u32,
    pub cumulative_rounds_used: u32,
    pub paid_llm_calls: u32,
    pub benchmark_sha256: Option<String>,
    pub blind_ab_winner: Option<String>,
    pub requires_owner_approval_to_swap_pin: bool,
    pub updated_at: Option<String>,
    pub rounds: Vec<HillClimbRoundSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunsResponse {
    pub schema_version: String,
    pub generated_at: String,
    pub hard_max_rounds_cap: u32,
    pub offline_layer_zero_default: bool,
    pub total_runs: usize,
    pub passing_runs: usize,
    pub escalated_runs: usize,
    pub runs: Vec<HillClimbRunSummary>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReproPlanRequest {
    title: Option<String>,
    incident_summary: Option<String>,
    error_log: Option<String>,
    stack_trace: Option<String>,
    surface: Option<ReproSurface>,
    baseline_ref: Option<String>,
    target_ref: Option<String>,
    affected_route: Option<String>,
    target_url: Option<String>,
    selectors: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReproDecisionRequest {
    decision: String,
    reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedReproStore {
    schema_version: String,
    runs: Vec<OncallReproPlan>,
}

#[derive(Debug)]
struct OncallError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl OncallError {
    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
        }
    }

    fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code,
            message: message.into(),
        }
    }

    fn internal(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code,
            message: message.into(),
        }
    }
}

pub struct OncallReproContext<'a> {
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub actor: &'a str,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub class_b_off: bool,
}

pub fn is_oncall_repro_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV)
        .ok()
        .map(|raw| {
            matches!(
                raw.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn dir_locks() -> &'static StdMutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>> {
    static LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn lock_for_data_dir(data_dir: &Path) -> Arc<AsyncMutex<()>> {
    let key = data_dir.to_path_buf();
    let mut guard = dir_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
    )
}

pub async fn try_handle_oncall_repro(
    method: &Method,
    decoded_path: &str,
    ctx: &OncallReproContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = decoded_path.strip_prefix("/api/oncall")?;
    let clean = rest.trim_end_matches('/');
    if ctx.class_b_off {
        return Some(json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "capability_unavailable",
            "On-call auto-repro is disabled because AFDESK_B_OFF=1.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let segments: Vec<&str> = clean
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    match (method, segments.as_slice()) {
        (&Method::POST, ["repro-plan"]) => {
            if ctx.host_mode == HostMode::BootHold {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            Some(handle_create_repro_plan(ctx).await)
        }
        (_, ["repro-plan"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/oncall/repro-plan",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::GET | &Method::HEAD, ["repro-runs"]) => Some(handle_list_repro_runs(ctx).await),
        (_, ["repro-runs"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "GET is required for /api/oncall/repro-runs",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::POST, ["repro-runs", plan_id, "decision"]) => {
            if ctx.host_mode == HostMode::BootHold {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            Some(handle_decide_repro_run(plan_id, ctx).await)
        }
        (_, ["repro-runs", _, "decision"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/oncall/repro-runs/{planId}/decision",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::GET | &Method::HEAD, ["hill-climb-runs"]) => {
            Some(handle_list_hill_climb_runs(ctx).await)
        }
        (_, ["hill-climb-runs"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "GET is required for /api/oncall/hill-climb-runs",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        _ => None,
    }
}

fn error_response(err: OncallError, ctx: &OncallReproContext<'_>) -> Response<Full<Bytes>> {
    json_error_opts(err.status, err.code, &err.message, ctx.csp_host, ctx.skip_csp)
}

async fn handle_create_repro_plan(ctx: &OncallReproContext<'_>) -> Response<Full<Bytes>> {
    if ctx.body.len() > MAX_INCIDENT_TEXT_BYTES {
        return error_response(
            OncallError::bad_request(
                "payload_too_large",
                format!("Incident payload exceeds {MAX_INCIDENT_TEXT_BYTES} bytes."),
            ),
            ctx,
        );
    }
    let req: ReproPlanRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return error_response(
                OncallError::bad_request("invalid_json", format!("Invalid JSON body: {err}")),
                ctx,
            );
        }
    };

    let plan = match build_repro_plan(req) {
        Ok(plan) => plan,
        Err(err) => return error_response(err, ctx),
    };

    if let Err(err) = verify_plan_clean_of_secrets(&plan) {
        return error_response(err, ctx);
    }

    let lock = lock_for_data_dir(ctx.data_dir);
    let _guard = lock.lock().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let plan_to_store = plan.clone();
    let persist_res = tokio::task::spawn_blocking(move || persist_new_plan(&data_dir, plan_to_store))
        .await
        .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
        .and_then(|inner| inner);

    match persist_res {
        Ok(()) => json_response_opts(
            StatusCode::CREATED,
            &json!({ "plan": plan }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => error_response(err, ctx),
    }
}

async fn handle_list_repro_runs(ctx: &OncallReproContext<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let limit = match parse_limit_param(q.get("limit").map(String::as_str), MAX_REPRO_RUNS_STORED) {
        Ok(limit) => limit,
        Err(err) => return error_response(err, ctx),
    };

    let lock = lock_for_data_dir(ctx.data_dir);
    let _guard = lock.lock().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let load_res = tokio::task::spawn_blocking(move || load_repro_runs(&data_dir))
        .await
        .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
        .and_then(|inner| inner);

    let runs = match load_res {
        Ok(runs) => runs,
        Err(err) => return error_response(err, ctx),
    };

    let awaiting_approval = runs
        .iter()
        .filter(|r| r.approval_status == ReproApprovalStatus::AwaitingOwnerApproval)
        .count();
    let approved = runs
        .iter()
        .filter(|r| r.approval_status == ReproApprovalStatus::ApprovedForSandbox)
        .count();
    let rejected = runs
        .iter()
        .filter(|r| r.approval_status == ReproApprovalStatus::Rejected)
        .count();
    let total = runs.len();
    let limited_runs = runs.into_iter().take(limit).collect();

    let payload = OncallReproRunsResponse {
        schema_version: ONCALL_REPRO_SCHEMA_VERSION.to_string(),
        generated_at: Utc::now().to_rfc3339(),
        total,
        awaiting_approval,
        approved,
        rejected,
        runs: limited_runs,
    };

    match serde_json::to_string(&payload) {
        Ok(serialized) if inspect_text_clean(&serialized).is_ok() => json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        _ => error_response(
            OncallError::unprocessable(
                "secret_redaction_failed",
                "Refused to return repro runs containing unredacted secrets.",
            ),
            ctx,
        ),
    }
}

async fn handle_decide_repro_run(
    plan_id: &str,
    ctx: &OncallReproContext<'_>,
) -> Response<Full<Bytes>> {
    if !is_valid_plan_id(plan_id) {
        return error_response(
            OncallError::bad_request("invalid_plan_id", "Invalid repro plan identifier."),
            ctx,
        );
    }
    if ctx.body.len() > MAX_INCIDENT_TEXT_BYTES {
        return error_response(
            OncallError::bad_request("payload_too_large", "Decision payload is too large."),
            ctx,
        );
    }
    let req: ReproDecisionRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return error_response(
                OncallError::bad_request("invalid_json", format!("Invalid JSON body: {err}")),
                ctx,
            );
        }
    };

    let target_status = match req.decision.trim().to_ascii_lowercase().as_str() {
        "approve" => ReproApprovalStatus::ApprovedForSandbox,
        "reject" => ReproApprovalStatus::Rejected,
        _ => {
            return error_response(
                OncallError::bad_request(
                    "invalid_decision",
                    "decision must be either 'approve' or 'reject'.",
                ),
                ctx,
            );
        }
    };

    let clean_reason = req
        .reason
        .map(|raw| redact_and_bound_text(&raw, MAX_REASON_CHARS).0)
        .filter(|s| !s.is_empty());
    let clean_actor = redact_and_bound_text(ctx.actor, 120).0;

    let lock = lock_for_data_dir(ctx.data_dir);
    let _guard = lock.lock().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let owned_plan_id = plan_id.to_string();
    let update_res = tokio::task::spawn_blocking(move || {
        apply_plan_decision(
            &data_dir,
            &owned_plan_id,
            target_status,
            clean_actor,
            clean_reason,
        )
    })
    .await
    .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
    .and_then(|inner| inner);

    match update_res {
        Ok(updated) => json_response_opts(
            StatusCode::OK,
            &json!({ "plan": updated }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => error_response(err, ctx),
    }
}

async fn handle_list_hill_climb_runs(ctx: &OncallReproContext<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let limit = match parse_limit_param(q.get("limit").map(String::as_str), MAX_HILL_CLIMB_RUNS) {
        Ok(limit) => limit,
        Err(err) => return error_response(err, ctx),
    };

    let data_dir = ctx.data_dir.to_path_buf();
    let load_res = tokio::task::spawn_blocking(move || load_hill_climb_runs(&data_dir, limit))
        .await
        .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
        .and_then(|inner| inner);

    let runs = match load_res {
        Ok(runs) => runs,
        Err(err) => return error_response(err, ctx),
    };

    let total_runs = runs.len();
    let passing_runs = runs.iter().filter(|r| r.verdict == "PASS").count();
    let escalated_runs = runs
        .iter()
        .filter(|r| r.verdict == "ESCALATE_STEP_BACK" || r.verdict == "BLOCKED_ARCH_GAP")
        .count();

    let payload = HillClimbRunsResponse {
        schema_version: HILL_CLIMB_SUMMARY_SCHEMA_VERSION.to_string(),
        generated_at: Utc::now().to_rfc3339(),
        hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
        offline_layer_zero_default: true,
        total_runs,
        passing_runs,
        escalated_runs,
        runs,
    };

    match serde_json::to_string(&payload) {
        Ok(serialized) if inspect_text_clean(&serialized).is_ok() => json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        _ => error_response(
            OncallError::unprocessable(
                "secret_redaction_failed",
                "Refused to return hill-climb summaries containing unredacted secrets.",
            ),
            ctx,
        ),
    }
}

fn parse_limit_param(raw: Option<&str>, max_limit: usize) -> Result<usize, OncallError> {
    let Some(val) = raw else {
        return Ok(max_limit);
    };
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(OncallError::bad_request(
            "invalid_limit",
            "limit query parameter must be a positive integer.",
        ));
    }
    let parsed = trimmed.parse::<usize>().map_err(|_| {
        OncallError::bad_request(
            "invalid_limit",
            "limit query parameter must be a positive integer.",
        )
    })?;
    if parsed == 0 || parsed > max_limit {
        return Err(OncallError::bad_request(
            "invalid_limit",
            format!("limit must be between 1 and {max_limit}."),
        ));
    }
    Ok(parsed)
}

fn is_valid_plan_id(plan_id: &str) -> bool {
    !plan_id.is_empty()
        && plan_id.len() <= 64
        && plan_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn validate_safe_git_ref(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_GIT_REF_LEN {
        return Err("git ref must be between 1 and 64 characters");
    }
    if trimmed.starts_with('-')
        || trimmed.starts_with('/')
        || trimmed.ends_with('/')
        || trimmed.ends_with('.')
        || trimmed.contains("..")
        || trimmed.contains("//")
        || trimmed.contains("@{")
        || trimmed.contains('\\')
    {
        return Err("git ref contains forbidden syntax");
    }
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'~' | b'^'));
    if !valid_chars {
        return Err("git ref contains disallowed characters");
    }
    Ok(trimmed.to_string())
}

fn validate_and_redact_target_url(raw: Option<String>) -> Result<(Option<String>, bool), OncallError> {
    let Some(raw_url) = raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Ok((None, false));
    };
    let parsed = Url::parse(&raw_url).map_err(|_| {
        OncallError::bad_request(
            "invalid_target_url",
            "targetUrl must be a valid http:// or https:// URL.",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(OncallError::bad_request(
            "invalid_target_url",
            "Only http:// and https:// URLs are permitted for sandboxed repro plans.",
        ));
    }
    let url_redacted = redact_url_value(&raw_url);
    let fully_redacted = redact_sensitive_text_untruncated(&url_redacted);
    let changed = fully_redacted != raw_url;
    Ok((Some(truncate_chars(&fully_redacted, 512)), changed))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            break;
        }
        out.push(ch);
    }
    out
}

fn redact_and_bound_text(raw: &str, max_chars: usize) -> (String, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), false);
    }
    let redacted = redact_sensitive_text_untruncated(trimmed);
    let changed = redacted != trimmed;
    (truncate_chars(&redacted, max_chars), changed)
}

fn build_repro_plan(req: ReproPlanRequest) -> Result<OncallReproPlan, OncallError> {
    let mut redacted_field_count = 0usize;

    let (title_clean, title_redacted) =
        redact_and_bound_text(req.title.as_deref().unwrap_or(""), MAX_TITLE_CHARS);
    if title_redacted {
        redacted_field_count += 1;
    }

    let (summary_clean, summary_redacted) = redact_and_bound_text(
        req.incident_summary.as_deref().unwrap_or(""),
        MAX_SUMMARY_CHARS,
    );
    if summary_redacted {
        redacted_field_count += 1;
    }

    let (error_log_clean, log_redacted) =
        redact_and_bound_text(req.error_log.as_deref().unwrap_or(""), MAX_SUMMARY_CHARS);
    if log_redacted {
        redacted_field_count += 1;
    }

    let (stack_clean, stack_redacted) =
        redact_and_bound_text(req.stack_trace.as_deref().unwrap_or(""), MAX_SUMMARY_CHARS);
    if stack_redacted {
        redacted_field_count += 1;
    }

    let (route_clean, route_redacted) =
        redact_and_bound_text(req.affected_route.as_deref().unwrap_or(""), 256);
    if route_redacted {
        redacted_field_count += 1;
    }
    let affected_route = if route_clean.is_empty() {
        None
    } else {
        Some(route_clean)
    };

    let (target_url, url_redacted) = validate_and_redact_target_url(req.target_url)?;
    if url_redacted {
        redacted_field_count += 1;
    }

    if title_clean.is_empty() && summary_clean.is_empty() && error_log_clean.is_empty() {
        return Err(OncallError::bad_request(
            "empty_incident",
            "Provide at least one of title, incidentSummary, or errorLog.",
        ));
    }

    let baseline_ref = validate_safe_git_ref(
        req.baseline_ref
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_BASELINE_REF),
    )
    .map_err(|msg| OncallError::bad_request("invalid_git_ref", format!("baselineRef: {msg}")))?;

    let target_ref = validate_safe_git_ref(
        req.target_ref
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_TARGET_REF),
    )
    .map_err(|msg| OncallError::bad_request("invalid_git_ref", format!("targetRef: {msg}")))?;

    let mut explicit_selectors = Vec::new();
    if let Some(raw_selectors) = req.selectors {
        for raw_sel in raw_selectors.into_iter().take(MAX_SELECTORS) {
            let (clean_sel, sel_redacted) = redact_and_bound_text(&raw_sel, 160);
            if sel_redacted {
                redacted_field_count += 1;
            }
            if !clean_sel.is_empty() {
                explicit_selectors.push(clean_sel);
            }
        }
    }

    let combined_text = [
        title_clean.as_str(),
        summary_clean.as_str(),
        error_log_clean.as_str(),
        stack_clean.as_str(),
        affected_route.as_deref().unwrap_or(""),
        target_url.as_deref().unwrap_or(""),
    ]
    .join("\n");

    let signals = parse_incident_signals(&combined_text, affected_route.as_deref(), &explicit_selectors);
    let surface = req.surface.unwrap_or_else(|| infer_surface(&combined_text, &signals));
    let severity = infer_severity(&combined_text, &signals);

    let effective_title = if !title_clean.is_empty() {
        title_clean
    } else {
        derive_title_from_summary(&summary_clean, &error_log_clean)
    };
    let effective_summary = if !summary_clean.is_empty() {
        summary_clean
    } else if !error_log_clean.is_empty() {
        error_log_clean
    } else {
        effective_title.clone()
    };

    let steps = build_bounded_repro_steps(
        surface,
        &baseline_ref,
        &target_ref,
        affected_route.as_deref(),
        target_url.as_deref(),
        &signals,
    );

    let canonical_spec = json!({
        "schemaVersion": ONCALL_REPRO_SCHEMA_VERSION,
        "title": effective_title,
        "incidentSummary": effective_summary,
        "surface": surface,
        "severity": severity,
        "baselineRef": baseline_ref,
        "targetRef": target_ref,
        "affectedRoute": affected_route,
        "targetUrl": target_url,
        "signals": signals,
        "steps": steps,
    });
    let canonical_bytes = serde_json::to_vec(&canonical_spec)
        .map_err(|err| OncallError::internal("serialize_failed", err.to_string()))?;
    let spec_sha256 = sha256_hex(&canonical_bytes);
    let short_hash = sha256_short_hex(&canonical_bytes);
    let unique_suffix = &Uuid::new_v4().simple().to_string()[..8];
    let plan_id = format!("repro-{short_hash}-{unique_suffix}");
    let now = Utc::now().to_rfc3339();

    let evidence_receipt = ReproEvidenceReceipt {
        spec_sha256,
        redaction_applied: redacted_field_count > 0,
        redacted_field_count,
        paid_llm_calls: 0,
        auto_mutate: false,
        not_af_run_done: true,
        verified_scope: vec![
            "incident_parsed_deterministically".to_string(),
            "secret_redaction_clean".to_string(),
            "git_refs_validated".to_string(),
            "readonly_sandbox_bounds_enforced".to_string(),
        ],
        unverified_scope: vec![
            "live_sandbox_execution_awaiting_owner_approval".to_string(),
            "baseline_vs_target_diff_not_executed".to_string(),
            "not_af_run_done_or_merge_approval".to_string(),
        ],
    };

    Ok(OncallReproPlan {
        schema_version: ONCALL_REPRO_SCHEMA_VERSION.to_string(),
        plan_id,
        created_at: now.clone(),
        updated_at: now,
        title: effective_title,
        incident_summary: effective_summary,
        surface,
        severity,
        baseline_ref,
        target_ref,
        affected_route,
        target_url,
        execution_mode: "read_only_sandbox".to_string(),
        approval_status: ReproApprovalStatus::AwaitingOwnerApproval,
        decision_actor: None,
        decision_reason: None,
        decided_at: None,
        signals,
        steps,
        evidence_receipt,
    })
}

fn derive_title_from_summary(summary: &str, error_log: &str) -> String {
    let source = if !summary.is_empty() { summary } else { error_log };
    let first_line = source.lines().next().unwrap_or("On-call incident").trim();
    truncate_chars(first_line, 96)
}

pub fn parse_incident_signals(
    text: &str,
    explicit_route: Option<&str>,
    explicit_selectors: &[String],
) -> ParsedIncidentSignals {
    let mut http_statuses = BTreeSet::new();
    let mut error_classes = BTreeSet::new();
    let mut routes = BTreeSet::new();
    let mut selectors = BTreeSet::new();
    let mut candidate_refs = BTreeSet::new();
    let mut journeys = BTreeSet::new();

    if let Some(route) = explicit_route.map(str::trim).filter(|s| s.starts_with('/')) {
        routes.insert(route.to_string());
    }
    for sel in explicit_selectors {
        selectors.insert(sel.clone());
    }

    let lower = text.to_ascii_lowercase();
    for code in [400u16, 401, 403, 404, 408, 409, 422, 429, 500, 502, 503, 504] {
        let token = code.to_string();
        if contains_status_token(&lower, &token) {
            http_statuses.insert(code);
        }
    }

    let known_errors = [
        ("typeerror", "TypeError"),
        ("referenceerror", "ReferenceError"),
        ("syntaxerror", "SyntaxError"),
        ("timeouterror", "TimeoutError"),
        ("assertionerror", "AssertionError"),
        ("panic", "RustPanic"),
        ("sqlite_busy", "SQLITE_BUSY"),
        ("econnrefused", "ECONNREFUSED"),
        ("cors", "CorsError"),
        ("oom", "OutOfMemory"),
        ("hydration", "HydrationMismatch"),
        ("vertical crush", "VerticalCrush"),
        ("overflow", "LayoutOverflow"),
    ];
    for (needle, label) in known_errors {
        if lower.contains(needle) {
            error_classes.insert(label.to_string());
        }
    }

    for raw_token in text.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | '`')
    }) {
        let token = raw_token.trim_matches(|c: char| matches!(c, '.' | ':' | '!'));
        if token.is_empty() {
            continue;
        }
        if (token.starts_with("testid:")
            || token.starts_with("gpui-id:")
            || token.starts_with("ios-id:")
            || token.starts_with("android-tag:")
            || token.starts_with("api:"))
            && selectors.len() < MAX_SELECTORS
        {
            selectors.insert(truncate_chars(token, 128));
        }
        if (token.starts_with("/api/")
            || token.starts_with("/bots")
            || token.starts_with("/inbox")
            || token.starts_with("/projects")
            || token.starts_with("/settings")
            || token.starts_with("/incidents")
            || token.starts_with("/health-studio"))
            && routes.len() < MAX_ROUTES
        {
            let clean_route = token.split('?').next().unwrap_or(token);
            routes.insert(truncate_chars(clean_route, 128));
        }
        if is_commit_sha_token(token) && candidate_refs.len() < MAX_SIGNALS_PER_KIND {
            candidate_refs.insert(token.to_string());
        }
    }

    let journey_hints = [
        ("bot", "bot_chat"),
        ("room", "group_room"),
        ("stop & send", "group_room"),
        ("inbox", "approvals_estop"),
        ("estop", "approvals_estop"),
        ("approval", "approvals_estop"),
        ("qa", "qa_pane"),
        ("browser", "qa_pane"),
        ("cdp", "qa_pane"),
        ("tailscale", "settings_pairing"),
        ("pair", "settings_pairing"),
        ("qr", "settings_pairing"),
        ("health-summary", "health_studio"),
        ("hill-climb", "health_studio"),
        ("project", "home_projects"),
        ("session", "home_projects"),
    ];
    for (hint, journey) in journey_hints {
        if lower.contains(hint) {
            journeys.insert(journey.to_string());
        }
    }
    if journeys.is_empty() {
        journeys.insert("qa_pane".to_string());
    }

    ParsedIncidentSignals {
        http_statuses: http_statuses.into_iter().take(MAX_SIGNALS_PER_KIND).collect(),
        error_classes: error_classes.into_iter().take(MAX_SIGNALS_PER_KIND).collect(),
        routes: routes.into_iter().take(MAX_ROUTES).collect(),
        selectors: selectors.into_iter().take(MAX_SELECTORS).collect(),
        candidate_refs: candidate_refs.into_iter().take(MAX_SIGNALS_PER_KIND).collect(),
        feature_map_journeys: journeys.into_iter().take(MAX_SIGNALS_PER_KIND).collect(),
    }
}

fn contains_status_token(lower_text: &str, code: &str) -> bool {
    let bytes = lower_text.as_bytes();
    let needle = code.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = lower_text[start..].find(code) {
        let pos = start + rel;
        let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let end = pos + needle.len();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            let context_start = pos.saturating_sub(24);
            let ctx = &lower_text[context_start..end];
            if ctx.contains("http")
                || ctx.contains("status")
                || ctx.contains("error")
                || ctx.contains("code")
                || ctx.contains("returned")
                || ctx.contains("got")
            {
                return true;
            }
        }
        start = end;
    }
    false
}

fn is_commit_sha_token(token: &str) -> bool {
    let len = token.len();
    if !(7..=40).contains(&len) {
        return false;
    }
    let all_hex = token
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let has_alpha = token.bytes().any(|b| (b'a'..=b'f').contains(&b));
    all_hex && has_digit && has_alpha
}

fn contains_whole_word(lower_text: &str, word: &str) -> bool {
    let bytes = lower_text.as_bytes();
    let needle = word.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = lower_text[start..].find(word) {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = end;
    }
    false
}

fn infer_surface(text: &str, signals: &ParsedIncidentSignals) -> ReproSurface {
    if signals.selectors.iter().any(|s| s.starts_with("gpui-id:")) {
        return ReproSurface::Gpui;
    }
    if signals.selectors.iter().any(|s| s.starts_with("ios-id:")) {
        return ReproSurface::Ios;
    }
    if signals.selectors.iter().any(|s| s.starts_with("android-tag:")) {
        return ReproSurface::Android;
    }
    if signals.selectors.iter().any(|s| s.starts_with("testid:")) {
        return ReproSurface::Web;
    }
    let lower = text.to_ascii_lowercase();
    if contains_whole_word(&lower, "gpui") {
        return ReproSurface::Gpui;
    }
    if contains_whole_word(&lower, "ios")
        || contains_whole_word(&lower, "xcode")
        || contains_whole_word(&lower, "simctl")
    {
        return ReproSurface::Ios;
    }
    if contains_whole_word(&lower, "android") || contains_whole_word(&lower, "adb") {
        return ReproSurface::Android;
    }
    if signals.routes.iter().any(|r| r.starts_with("/api/"))
        && !contains_whole_word(&lower, "browser")
        && !contains_whole_word(&lower, "viewport")
    {
        return ReproSurface::Api;
    }
    ReproSurface::Web
}

fn infer_severity(text: &str, signals: &ParsedIncidentSignals) -> IncidentSeverity {
    let lower = text.to_ascii_lowercase();
    if lower.contains("sev0")
        || lower.contains("sev1")
        || lower.contains("critical")
        || lower.contains("data loss")
        || lower.contains("outage")
        || signals.error_classes.iter().any(|e| e == "RustPanic" || e == "OutOfMemory")
        || signals.http_statuses.iter().any(|&code| code >= 500)
    {
        return IncidentSeverity::Critical;
    }
    if lower.contains("sev2")
        || lower.contains("regression")
        || lower.contains("broken")
        || lower.contains("crash")
        || !signals.error_classes.is_empty()
        || !signals.http_statuses.is_empty()
    {
        return IncidentSeverity::High;
    }
    if lower.contains("slow") || lower.contains("flaky") || lower.contains("layout") {
        return IncidentSeverity::Medium;
    }
    IncidentSeverity::Low
}

fn build_bounded_repro_steps(
    surface: ReproSurface,
    baseline_ref: &str,
    target_ref: &str,
    affected_route: Option<&str>,
    target_url: Option<&str>,
    signals: &ParsedIncidentSignals,
) -> Vec<ReproStepSpec> {
    let probe_target = affected_route
        .or(target_url)
        .or_else(|| signals.routes.first().map(String::as_str))
        .unwrap_or("/");
    let journey_label = signals.feature_map_journeys.join(", ");
    let probe_tool = match surface {
        ReproSurface::Web => "qa_browser",
        ReproSurface::Gpui => "control_desk_gpui",
        ReproSurface::Ios | ReproSurface::Android => "qa_mobile_readonly",
        ReproSurface::Api => "http_readonly",
    };

    let mut steps = vec![
        ReproStepSpec {
            step_index: 1,
            id: "desk_doctor_preflight".to_string(),
            title: "사전 진단 게이트 확인".to_string(),
            tool: "desk-doctor".to_string(),
            target_ref: None,
            action_summary: "격리된 임시 홈·포트에서 desk-doctor --json으로 drivable=true와 hostMode 정상을 확인합니다."
                .to_string(),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 15,
        },
        ReproStepSpec {
            step_index: 2,
            id: "feature_map_selector_check".to_string(),
            title: "Feature Map 셀렉터·경로 정합성 검증".to_string(),
            tool: "feature-map".to_string(),
            target_ref: Some(target_ref.to_string()),
            action_summary: format!(
                "관련 여정({journey_label})의 Feature Map 셀렉터와 경로({probe_target})가 현재 코드와 일치하는지 정적으로 확인합니다."
            ),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 20,
        },
        ReproStepSpec {
            step_index: 3,
            id: "baseline_sandbox_probe".to_string(),
            title: format!("기준 커밋({baseline_ref}) 읽기 전용 재현 확인"),
            tool: probe_tool.to_string(),
            target_ref: Some(baseline_ref.to_string()),
            action_summary: format!(
                "격리 샌드박스에서 기준 커밋({baseline_ref})의 {probe_target} 경로를 읽기 전용으로 탐색하고 진단·화면을 수집합니다."
            ),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 60,
        },
        ReproStepSpec {
            step_index: 4,
            id: "target_sandbox_probe".to_string(),
            title: format!("비교 대상({target_ref}) 읽기 전용 재현 확인"),
            tool: probe_tool.to_string(),
            target_ref: Some(target_ref.to_string()),
            action_summary: format!(
                "동일 입력·뷰포트로 비교 대상({target_ref})의 {probe_target} 경로를 읽기 전용으로 재현하고 콘솔·HTTP 오류를 수집합니다."
            ),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 60,
        },
        ReproStepSpec {
            step_index: 5,
            id: "baseline_vs_target_diff".to_string(),
            title: "이전 커밋 대비 회귀 증거 비교".to_string(),
            tool: "qa_diff_report".to_string(),
            target_ref: Some(format!("{baseline_ref}..{target_ref}")),
            action_summary: format!(
                "{baseline_ref}와 {target_ref}의 화면·DOM·상태 코드를 비교해 회귀 여부를 판정합니다(시크릿 마스킹 필수)."
            ),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 30,
        },
        ReproStepSpec {
            step_index: 6,
            id: "seal_evidence_receipt".to_string(),
            title: "관찰 증거 영수증 봉인".to_string(),
            tool: "evidence-receipt".to_string(),
            target_ref: None,
            action_summary: "검증 완료 범위와 미검증 범위를 분리해 SHA-256 증거 리포트를 저장합니다(af run.done·머지 승인 대체 불가)."
                .to_string(),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 10,
        },
    ];

    if !signals.selectors.is_empty() && steps.len() < MAX_REPRO_STEPS {
        let joined = signals.selectors.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        steps.insert(
            4,
            ReproStepSpec {
                step_index: 5,
                id: "selector_targeted_capture".to_string(),
                title: "식별된 UI 셀렉터 바운딩·상태 점검".to_string(),
                tool: probe_tool.to_string(),
                target_ref: Some(target_ref.to_string()),
                action_summary: format!(
                    "장애 보고에서 추출한 셀렉터({joined})의 노출 상태·잘림·오버플로를 읽기 전용으로 측정합니다."
                ),
                read_only: true,
                requires_approval: true,
                max_duration_sec: 30,
            },
        );
        for (idx, step) in steps.iter_mut().enumerate() {
            step.step_index = idx + 1;
        }
    }

    steps.truncate(MAX_REPRO_STEPS);
    steps
}

fn verify_plan_clean_of_secrets(plan: &OncallReproPlan) -> Result<(), OncallError> {
    let serialized = serde_json::to_string(plan)
        .map_err(|err| OncallError::internal("serialize_failed", err.to_string()))?;
    inspect_text_clean(&serialized).map_err(|_| {
        OncallError::unprocessable(
            "secret_redaction_failed",
            "Refused to persist repro plan because unredacted secret material was detected.",
        )
    })
}

fn repro_store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ONCALL_SUBDIR).join(REPRO_RUNS_FILE)
}

fn load_repro_runs(data_dir: &Path) -> Result<Vec<OncallReproPlan>, OncallError> {
    let path = repro_store_path(data_dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path).map_err(|err| {
        OncallError::internal("repro_store_read_failed", format!("Failed to read store: {err}"))
    })?;
    let store: PersistedReproStore = serde_json::from_str(&raw).map_err(|err| {
        OncallError::internal(
            "repro_store_corrupt",
            format!("Corrupt on-call repro store: {err}"),
        )
    })?;
    Ok(store.runs)
}

fn save_repro_runs(data_dir: &Path, runs: &[OncallReproPlan]) -> Result<(), OncallError> {
    let dir = data_dir.join(ONCALL_SUBDIR);
    fs::create_dir_all(&dir).map_err(|err| {
        OncallError::internal("repro_store_mkdir_failed", format!("Failed to create dir: {err}"))
    })?;
    let store = PersistedReproStore {
        schema_version: ONCALL_REPRO_SCHEMA_VERSION.to_string(),
        runs: runs.to_vec(),
    };
    let encoded = serde_json::to_string_pretty(&store)
        .map_err(|err| OncallError::internal("serialize_failed", err.to_string()))?;
    inspect_text_clean(&encoded).map_err(|_| {
        OncallError::unprocessable(
            "secret_redaction_failed",
            "Refused to write on-call repro store containing unredacted secrets.",
        )
    })?;
    let target = repro_store_path(data_dir);
    let tmp = dir.join(format!(".{REPRO_RUNS_FILE}.{}.tmp", Uuid::new_v4().simple()));
    fs::write(&tmp, format!("{encoded}\n")).map_err(|err| {
        OncallError::internal("repro_store_write_failed", format!("Failed to write tmp: {err}"))
    })?;
    fs::rename(&tmp, &target).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        OncallError::internal(
            "repro_store_rename_failed",
            format!("Failed to commit store: {err}"),
        )
    })
}

fn persist_new_plan(data_dir: &Path, plan: OncallReproPlan) -> Result<(), OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    runs.insert(0, plan);
    if runs.len() > MAX_REPRO_RUNS_STORED {
        runs.truncate(MAX_REPRO_RUNS_STORED);
    }
    save_repro_runs(data_dir, &runs)
}

fn apply_plan_decision(
    data_dir: &Path,
    plan_id: &str,
    target_status: ReproApprovalStatus,
    actor: String,
    reason: Option<String>,
) -> Result<OncallReproPlan, OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    let Some(entry) = runs.iter_mut().find(|r| r.plan_id == plan_id) else {
        return Err(OncallError::not_found(
            "plan_not_found",
            format!("Repro plan '{plan_id}' was not found."),
        ));
    };
    if entry.approval_status != ReproApprovalStatus::AwaitingOwnerApproval {
        return Err(OncallError::conflict(
            "already_decided",
            format!("Repro plan '{plan_id}' has already been decided."),
        ));
    }
    let now = Utc::now().to_rfc3339();
    entry.approval_status = target_status;
    entry.decision_actor = if actor.is_empty() {
        Some("owner".to_string())
    } else {
        Some(actor)
    };
    entry.decision_reason = reason;
    entry.decided_at = Some(now.clone());
    entry.updated_at = now;
    let updated = entry.clone();
    verify_plan_clean_of_secrets(&updated)?;
    save_repro_runs(data_dir, &runs)?;
    Ok(updated)
}

fn load_hill_climb_runs(
    data_dir: &Path,
    limit: usize,
) -> Result<Vec<HillClimbRunSummary>, OncallError> {
    let eval_root = data_dir.join(SKILL_EVAL_SUBDIR);
    if !eval_root.exists() {
        return Ok(Vec::new());
    }

    let mut summaries = Vec::new();
    let runs_dir = eval_root.join(SKILL_EVAL_RUNS_SUBDIR);
    if runs_dir.is_dir() {
        let mut files: Vec<PathBuf> = fs::read_dir(&runs_dir)
            .map_err(|err| {
                OncallError::internal(
                    "hill_climb_read_failed",
                    format!("Failed to list hill-climb runs: {err}"),
                )
            })?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        files.sort();
        files.reverse();

        for file_path in files.into_iter().take(MAX_HILL_CLIMB_RUNS) {
            let Ok(meta) = fs::metadata(&file_path) else {
                continue;
            };
            if meta.len() > MAX_HILL_CLIMB_FILE_BYTES {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&file_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            if let Some(summary) = parse_hill_climb_run_value(&file_path, &val) {
                summaries.push(summary);
            }
        }
    }

    let ledger_path = eval_root.join(SKILL_EVAL_LEDGER_FILE);
    if ledger_path.is_file()
        && let Ok(meta) = fs::metadata(&ledger_path)
        && meta.len() <= MAX_HILL_CLIMB_FILE_BYTES
        && let Ok(raw) = fs::read_to_string(&ledger_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        append_ledger_only_summaries(&val, &mut summaries);
    }

    summaries.truncate(limit);
    Ok(summaries)
}

fn round_score(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 10_000.0).round() / 10_000.0
}

fn parse_hill_climb_run_value(path: &Path, val: &Value) -> Option<HillClimbRunSummary> {
    let obj = val.as_object()?;
    let verdict = obj
        .get("verdict")
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 64).0)
        .filter(|s| !s.is_empty())?;
    let incumbent = obj.get("incumbent").and_then(Value::as_object);
    let baseline = obj.get("baseline").and_then(Value::as_object).or(incumbent);
    let skill_id = incumbent
        .and_then(|m| m.get("skillId"))
        .or_else(|| obj.get("skillId"))
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 128).0)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown-skill")
                .to_string()
        });
    let skill_version = incumbent
        .and_then(|m| m.get("skillVersion"))
        .or_else(|| obj.get("skillVersion"))
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 64).0)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "1.0.0".to_string());

    let baseline_score = round_score(
        baseline
            .and_then(|m| m.get("score"))
            .or_else(|| obj.get("baselineScore"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
    );
    let best_score = round_score(
        incumbent
            .and_then(|m| m.get("score"))
            .or_else(|| obj.get("bestScore"))
            .and_then(Value::as_f64)
            .unwrap_or(baseline_score),
    );
    let skill_lift = round_score(best_score - baseline_score);

    let max_rounds = obj
        .get("maxRounds")
        .and_then(Value::as_u64)
        .map(|v| (v as u32).clamp(1, MAX_HILL_ROUNDS_CAP))
        .unwrap_or(MAX_HILL_ROUNDS_CAP);
    let rounds_executed = obj
        .get("roundsExecuted")
        .and_then(Value::as_u64)
        .map(|v| (v as u32).min(MAX_HILL_ROUNDS_CAP))
        .unwrap_or(0);
    let cumulative_rounds_used = obj
        .get("cumulativeRoundsUsed")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(rounds_executed);
    let paid_llm_calls = obj
        .get("paidLlmCalls")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(0);
    let benchmark_sha256 = obj
        .get("benchmarkSha256")
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 80).0)
        .filter(|s| !s.is_empty());
    let blind_ab_winner = obj
        .get("blindAbWinner")
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 64).0)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if skill_lift > 0.0 {
                Some("candidate".to_string())
            } else {
                Some("incumbent".to_string())
            }
        });
    let updated_at = obj
        .get("generatedAt")
        .or_else(|| obj.get("updatedAt"))
        .and_then(Value::as_str)
        .map(|s| redact_and_bound_text(s, 64).0)
        .filter(|s| !s.is_empty());

    let mut rounds = Vec::new();
    if let Some(raw_rounds) = obj.get("rounds").and_then(Value::as_array) {
        for (idx, item) in raw_rounds.iter().take(MAX_HILL_ROUNDS_CAP as usize).enumerate() {
            let Some(r) = item.as_object() else {
                continue;
            };
            let round_number = r
                .get("round")
                .or_else(|| r.get("roundNumber"))
                .and_then(Value::as_u64)
                .map(|v| v as u32)
                .unwrap_or((idx + 1) as u32);
            let candidate_label = r
                .get("description")
                .or_else(|| r.get("candidateLabel"))
                .and_then(Value::as_str)
                .map(|s| redact_and_bound_text(s, 120).0)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("candidate_round_{round_number}"));
            let inc_score = round_score(
                r.get("incumbentScore")
                    .and_then(Value::as_f64)
                    .unwrap_or(baseline_score),
            );
            let cand_score = round_score(
                r.get("candidateScore")
                    .or_else(|| r.get("candidate").and_then(|c| c.get("score")))
                    .and_then(Value::as_f64)
                    .unwrap_or(inc_score),
            );
            let accepted = r.get("accepted").and_then(Value::as_bool).unwrap_or(false);
            let reason = r
                .get("reason")
                .and_then(Value::as_str)
                .map(|s| redact_and_bound_text(s, 160).0)
                .unwrap_or_default();
            let estimated_cost_usd = round_score(
                r.get("estimatedCostUsd")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            );
            rounds.push(HillClimbRoundSummary {
                round_number,
                candidate_label,
                incumbent_score: inc_score,
                candidate_score: cand_score,
                score_delta: round_score(cand_score - inc_score),
                accepted,
                reason,
                estimated_cost_usd,
            });
        }
    }

    let run_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| redact_and_bound_text(s, 96).0)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("hc-{skill_id}"));

    Some(HillClimbRunSummary {
        run_id,
        skill_id,
        skill_version,
        verdict,
        baseline_score,
        best_score,
        skill_lift,
        rounds_executed,
        max_rounds,
        hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
        cumulative_rounds_used,
        paid_llm_calls,
        benchmark_sha256,
        blind_ab_winner,
        requires_owner_approval_to_swap_pin: true,
        updated_at,
        rounds,
    })
}

fn append_ledger_only_summaries(val: &Value, summaries: &mut Vec<HillClimbRunSummary>) {
    let Some(entries) = val.get("entries").and_then(Value::as_object) else {
        return;
    };
    let existing_keys: BTreeSet<(String, Option<String>)> = summaries
        .iter()
        .map(|s| (s.skill_id.clone(), s.benchmark_sha256.clone()))
        .collect();
    for (raw_key, entry) in entries {
        if summaries.len() >= MAX_HILL_CLIMB_RUNS {
            break;
        }
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let skill_id = obj
            .get("skillId")
            .and_then(Value::as_str)
            .map(|s| redact_and_bound_text(s, 128).0)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| redact_and_bound_text(raw_key, 128).0);
        let benchmark_sha256 = obj
            .get("benchmarkSha256")
            .and_then(Value::as_str)
            .map(|s| redact_and_bound_text(s, 80).0)
            .filter(|s| !s.is_empty());
        if existing_keys.contains(&(skill_id.clone(), benchmark_sha256.clone())) {
            continue;
        }
        let rounds_used = obj
            .get("roundsUsed")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or(0);
        let verdict = obj
            .get("lastVerdict")
            .and_then(Value::as_str)
            .map(|s| redact_and_bound_text(s, 64).0)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let short_key = sha256_short_hex(raw_key.as_bytes());
        summaries.push(HillClimbRunSummary {
            run_id: format!("ledger-{short_key}"),
            skill_id,
            skill_version: "pinned".to_string(),
            verdict,
            baseline_score: 0.0,
            best_score: 0.0,
            skill_lift: 0.0,
            rounds_executed: rounds_used.min(MAX_HILL_ROUNDS_CAP),
            max_rounds: MAX_HILL_ROUNDS_CAP,
            hard_max_rounds_cap: MAX_HILL_ROUNDS_CAP,
            cumulative_rounds_used: rounds_used,
            paid_llm_calls: 0,
            benchmark_sha256,
            blind_ab_winner: None,
            requires_owner_approval_to_swap_pin: true,
            updated_at: None,
            rounds: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_safe_git_ref_rejects_shell_injection_and_traversal() {
        assert!(validate_safe_git_ref("main").is_ok());
        assert!(validate_safe_git_ref("HEAD~1").is_ok());
        assert!(validate_safe_git_ref("feat/195-oncall_repro.v1").is_ok());
        assert!(validate_safe_git_ref("--exec=rm").is_err());
        assert!(validate_safe_git_ref("main..evil").is_err());
        assert!(validate_safe_git_ref("main;echo hi").is_err());
        assert!(validate_safe_git_ref("main$(whoami)").is_err());
        assert!(validate_safe_git_ref("").is_err());
    }

    #[test]
    fn parse_incident_signals_extracts_deterministic_tokens() {
        let signals = parse_incident_signals(
            "HTTP 503 TypeError on /api/bots/health-summary at commit 3d4212576 near testid:bots-page",
            None,
            &[],
        );
        assert!(signals.http_statuses.contains(&503));
        assert!(signals.error_classes.contains(&"TypeError".to_string()));
        assert!(signals.routes.contains(&"/api/bots/health-summary".to_string()));
        assert!(signals.selectors.contains(&"testid:bots-page".to_string()));
        assert!(signals.candidate_refs.contains(&"3d4212576".to_string()));
    }

    #[test]
    fn infer_surface_avoids_substring_false_positives_and_prefers_selectors() {
        let text = "Previous build [REDACTED sha256:9adbc1234567] failed on /bots";
        let signals = parse_incident_signals(text, Some("/bots"), &["testid:bots-page".to_string()]);
        assert_eq!(infer_surface(text, &signals), ReproSurface::Web);
    }
}
