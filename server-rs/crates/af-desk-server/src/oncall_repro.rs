use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use af_desk_db::migrate::{DbError, DeskDb};
use af_desk_db::qa_oncall_repro::OncallReproDispatch;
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
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use url::{Host, Url};
use uuid::Uuid;

use crate::boot_hold::boot_hold_response;
use crate::config::HostMode;
use crate::features::read_api::registry::Registry;
use crate::routes_batch1::{parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const ONCALL_REPRO_SCHEMA_VERSION: &str = "oncall-repro/1";
pub const MAX_INCIDENT_TEXT_BYTES: usize = 32 * 1024;
pub const MAX_REPRO_STEPS: usize = 12;
pub const MAX_REPRO_RUNS_STORED: usize = 100;
pub use crate::oncall_repro_switch::{
    CLASS_B_OFF_ENV, is_class_b_off_value, is_oncall_repro_disabled,
};

const DEFAULT_BASELINE_REF: &str = "HEAD~1";
const DEFAULT_TARGET_REF: &str = "main";
const MAX_GIT_REF_LEN: usize = 64;
const MAX_TITLE_CHARS: usize = 200;
const MAX_SUMMARY_CHARS: usize = 4_000;
const MAX_REASON_CHARS: usize = 500;
const MAX_SELECTORS: usize = 16;
const MAX_ROUTES: usize = 12;
const MAX_SIGNALS_PER_KIND: usize = 12;
const ONCALL_SUBDIR: &str = "oncall-repro";
const ONCALL_ARTIFACTS_SUBDIR: &str = "artifacts";
const REPRO_RUNS_FILE: &str = "runs.json";
const MAX_DEDUPE_KEY_CHARS: usize = 128;
const MAX_NODE_ID_CHARS: usize = 128;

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
pub struct ReproCleanupReceipt {
    pub cleaned_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qa_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_state: Option<String>,
    pub artifacts_removed: usize,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_receipt: Option<ReproCleanupReceipt>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproPlanView {
    #[serde(flatten)]
    pub plan: OncallReproPlan,
    pub lease_generation: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_lease: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_result: Option<serde_json::Value>,
}

impl OncallReproPlanView {
    fn from_binding(plan: OncallReproPlan, binding: Option<&serde_json::Value>) -> Self {
        let sanitized = binding.map(sanitize_binding);
        let binding = sanitized.as_ref();
        let lease_generation = binding
            .and_then(|b| b.get("generation"))
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let active_lease = binding.filter(|_| lease_generation > 0).cloned();
        let execution_result = binding.and_then(|b| {
            let outcome = b.get("outcome").and_then(serde_json::Value::as_str)?;
            Some(json!({
                "qaRequestId": b["requestId"],
                "generation": b["generation"],
                "nodeId": b["nodeId"],
                "deviceId": b["deviceId"],
                "executionId": b["executionId"],
                "leaseId": b["leaseId"],
                "verdict": b["verdict"],
                "code": b["code"],
                "outcome": outcome,
                "recordedAt": b["updatedAt"],
                "notAfRunDone": true,
            }))
        });
        Self {
            plan,
            lease_generation,
            active_lease,
            execution_result,
        }
    }
}

fn sanitize_binding(binding: &serde_json::Value) -> serde_json::Value {
    let mut clean = binding.clone();
    if let Some(map) = clean.as_object_mut() {
        for key in [
            "code",
            "reasonCode",
            "verdict",
            "deviceId",
            "nodeId",
            "targetNodeId",
        ] {
            if let Some(serde_json::Value::String(raw)) = map.get(key) {
                let bounded = redact_and_bound_text(raw, MAX_NODE_ID_CHARS).0;
                map.insert(key.to_string(), json!(bounded));
            }
        }
    }
    clean
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproRunsResponse {
    pub schema_version: String,
    pub generated_at: String,
    pub total: usize,
    pub awaiting_approval: usize,
    pub approved: usize,
    pub rejected: usize,
    pub runs: Vec<OncallReproPlanView>,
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
    #[serde(alias = "idempotencyKey")]
    dedupe_key: Option<String>,
    inactive: Option<bool>,
    signal_state: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReproDecisionRequest {
    decision: String,
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReproLeaseRequest {
    node_id: String,
    project_id: String,
    force_reassign: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReproCleanupRequest {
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
    fn qa_db_unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "qa_db_unavailable",
            message: "The QA lease store is not available on this server.".to_string(),
        }
    }

    fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
        }
    }

    fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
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

    fn from_db(err: DbError) -> Self {
        match err {
            DbError::NotFound { code, message } => Self::not_found(code, message),
            DbError::InvalidInput { code, message } => Self::bad_request(code, message),
            DbError::Conflict { code, message } => Self::conflict(code, message),
            DbError::Forbidden { code, message } => Self::forbidden(code, message),
            DbError::Gone { code, message } => Self {
                status: StatusCode::GONE,
                code,
                message,
            },
            other => Self::internal("qa_lease_store_failed", other.to_string()),
        }
    }
}

pub struct OncallReproContext<'a> {
    pub data_dir: &'a Path,
    pub db: Option<&'a Arc<DeskDb>>,
    pub host_mode: HostMode,
    pub actor: &'a str,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub class_b_off: bool,
}

pub fn is_owner_approval_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:") || actor.starts_with("ssh_attach:")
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
    let rest = if decoded_path == "/api/oncall" {
        ""
    } else {
        decoded_path.strip_prefix("/api/oncall/")?
    };
    let clean = rest.trim_end_matches('/');
    if ctx.class_b_off {
        return Some(crate::capability::unavailable_response_with_message(
            crate::capability::Capability::OncallRepro,
            crate::capability::Reason::Disabled,
            "On-call auto-repro is disabled because AFDESK_B_OFF=1.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    let segments: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();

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
        (&Method::POST, ["repro-runs", plan_id, "lease"]) => {
            if ctx.host_mode == HostMode::BootHold {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            Some(handle_claim_repro_lease(plan_id, ctx).await)
        }
        (_, ["repro-runs", _, "lease"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/oncall/repro-runs/{planId}/lease",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::POST, ["repro-runs", plan_id, "cleanup"]) => {
            if ctx.host_mode == HostMode::BootHold {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            Some(handle_cleanup_repro_run(plan_id, ctx).await)
        }
        (_, ["repro-runs", _, "cleanup"]) => Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/oncall/repro-runs/{planId}/cleanup",
            ctx.csp_host,
            ctx.skip_csp,
        )),
        _ => None,
    }
}

fn error_response(err: OncallError, ctx: &OncallReproContext<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        err.status,
        err.code,
        &err.message,
        ctx.csp_host,
        ctx.skip_csp,
    )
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
        Err(_) => {
            return error_response(
                OncallError::bad_request("invalid_json", "Request body must be valid JSON."),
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

    let guard = lock_for_data_dir(ctx.data_dir).lock_owned().await;
    let bindings = match load_qa_bindings(ctx.db).await {
        Ok(b) => b,
        Err(err) => return error_response(err, ctx),
    };
    let protected: HashSet<String> = bindings
        .iter()
        .filter(|(_, b)| binding_has_open_attempt(b))
        .map(|(plan_id, _)| plan_id.clone())
        .collect();
    let reserved: HashSet<String> = bindings.keys().cloned().collect();
    let data_dir = ctx.data_dir.to_path_buf();
    let plan_to_store = plan.clone();
    let evict_db = ctx.db.map(Arc::clone);
    let persist_res = tokio::task::spawn_blocking(move || {
        let _held = guard;
        let stored = persist_new_plan(
            &data_dir,
            plan_to_store,
            &PlanGuards {
                protected: &protected,
                reserved: &reserved,
            },
        )?;
        if let Some(db) = evict_db.as_ref()
            && let Err(err) = close_orphaned_repro_requests(db, &data_dir)
        {
            eprintln!(
                "oncall repro: sweeping QA requests of evicted plans failed: {}",
                err.message
            );
        }
        Ok(stored)
    })
    .await
    .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
    .and_then(|inner| inner);

    match persist_res {
        Ok((stored_plan, deduplicated, _)) => {
            let binding = bindings.get(&stored_plan.plan_id).cloned();
            let view = OncallReproPlanView::from_binding(stored_plan, binding.as_ref());
            json_response_opts(
                if deduplicated {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                },
                &json!({ "plan": view, "deduplicated": deduplicated }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => error_response(err, ctx),
    }
}

fn binding_has_open_attempt(binding: &serde_json::Value) -> bool {
    binding
        .get("requestState")
        .and_then(serde_json::Value::as_str)
        != Some("closed")
        && matches!(
            binding
                .get("attemptState")
                .and_then(serde_json::Value::as_str),
            Some("queued" | "leased" | "running")
        )
}

fn close_orphaned_repro_requests(db: &DeskDb, data_dir: &Path) -> Result<Vec<String>, OncallError> {
    let stored: HashSet<String> = load_repro_runs(data_dir)?
        .into_iter()
        .map(|plan| plan.plan_id)
        .collect();
    let mut orphans: Vec<String> = db
        .oncall_repro_bindings()
        .map_err(OncallError::from_db)?
        .into_iter()
        .filter(|(plan_id, binding)| {
            !stored.contains(plan_id)
                && binding
                    .get("requestState")
                    .and_then(serde_json::Value::as_str)
                    != Some("closed")
        })
        .map(|(plan_id, _)| plan_id)
        .collect();
    orphans.sort();
    let mut closed = Vec::new();
    for plan_id in orphans {
        match db.close_oncall_repro_request(&plan_id) {
            Ok(_) => closed.push(plan_id),
            Err(err) => eprintln!(
                "oncall repro: closing the QA request of evicted plan {plan_id} failed: {err}"
            ),
        }
    }
    Ok(closed)
}

async fn load_qa_bindings(
    db: Option<&Arc<DeskDb>>,
) -> Result<HashMap<String, serde_json::Value>, OncallError> {
    let Some(db) = db else {
        return Ok(HashMap::new());
    };
    let db = Arc::clone(db);
    tokio::task::spawn_blocking(move || db.oncall_repro_bindings())
        .await
        .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))?
        .map_err(OncallError::from_db)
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

    let mut runs = match load_res {
        Ok(runs) => runs,
        Err(err) => return error_response(err, ctx),
    };
    let mut bindings = match load_qa_bindings(ctx.db).await {
        Ok(b) => b,
        Err(err) => return error_response(err, ctx),
    };

    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    if scope.is_restricted() {
        let visible = match ctx.db {
            Some(db) => run_db(db, move |db| {
                let aliases = Registry::aliases(db)?;
                runs.retain(|plan| {
                    let binding = bindings.get(&plan.plan_id);
                    scope.allows_or_projectless(
                        binding.and_then(|binding| binding["projectId"].as_str()),
                        &aliases,
                    )
                });
                Ok((runs, bindings))
            })
            .await
            .map_err(OncallError::from_db),
            None => Ok((Vec::new(), bindings)),
        };
        (runs, bindings) = match visible {
            Ok(visible) => visible,
            Err(err) => return error_response(err, ctx),
        };
    }
    for plan in &mut runs {
        sanitize_loaded_plan(plan);
    }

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
    let limited_runs = runs
        .into_iter()
        .take(limit)
        .map(|plan| {
            let binding = bindings.get(&plan.plan_id).cloned();
            OncallReproPlanView::from_binding(plan, binding.as_ref())
        })
        .collect();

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
        Ok(serialized) if inspect_text_clean(&serialized).is_ok() => {
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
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
    if !is_owner_approval_actor(ctx.actor) {
        return error_response(
            OncallError::forbidden(
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may approve or reject repro plans.",
            ),
            ctx,
        );
    }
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
        Err(_) => {
            return error_response(
                OncallError::bad_request("invalid_json", "Request body must be valid JSON."),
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

    let guard = lock_for_data_dir(ctx.data_dir).lock_owned().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let owned_plan_id = plan_id.to_string();
    let update_res = tokio::task::spawn_blocking(move || {
        let _held = guard;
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
        Ok(updated) => {
            let binding = match load_qa_bindings(ctx.db).await {
                Ok(b) => b.get(&updated.plan_id).cloned(),
                Err(err) => return error_response(err, ctx),
            };
            json_response_opts(
                StatusCode::OK,
                &json!({ "plan": OncallReproPlanView::from_binding(updated, binding.as_ref()) }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => error_response(err, ctx),
    }
}

fn is_valid_safe_identifier(raw: &str, max_len: usize) -> bool {
    !raw.is_empty()
        && raw.len() <= max_len
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

async fn handle_claim_repro_lease(
    plan_id: &str,
    ctx: &OncallReproContext<'_>,
) -> Response<Full<Bytes>> {
    if !is_owner_approval_actor(ctx.actor) {
        return error_response(
            OncallError::forbidden(
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may claim or reassign repro leases.",
            ),
            ctx,
        );
    }
    if !is_valid_plan_id(plan_id) {
        return error_response(
            OncallError::bad_request("invalid_plan_id", "Invalid repro plan identifier."),
            ctx,
        );
    }
    if ctx.body.len() > MAX_INCIDENT_TEXT_BYTES {
        return error_response(
            OncallError::bad_request("payload_too_large", "Lease payload is too large."),
            ctx,
        );
    }
    let req: ReproLeaseRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return error_response(
                OncallError::bad_request("invalid_json", "Request body must be valid JSON."),
                ctx,
            );
        }
    };
    let node_id = req.node_id.trim().to_string();
    if !is_valid_safe_identifier(&node_id, MAX_NODE_ID_CHARS) {
        return error_response(
            OncallError::bad_request(
                "invalid_node_id",
                "nodeId must be 1..=128 safe ASCII characters.",
            ),
            ctx,
        );
    }
    let project_id = req.project_id.trim().to_string();
    if !is_valid_safe_identifier(&project_id, MAX_NODE_ID_CHARS) {
        return error_response(
            OncallError::bad_request(
                "invalid_project_id",
                "projectId must be 1..=128 safe ASCII characters.",
            ),
            ctx,
        );
    }
    let force_reassign = req.force_reassign.unwrap_or(false);
    let Some((approved_by, approved_by_kind)) = approver_label_and_kind(ctx.actor) else {
        return error_response(
            OncallError::forbidden(
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may claim or reassign repro leases.",
            ),
            ctx,
        );
    };

    let guard = lock_for_data_dir(ctx.data_dir).lock_owned().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let owned_plan_id = plan_id.to_string();
    let plan = match tokio::task::spawn_blocking(move || {
        load_plan_for_dispatch(&data_dir, &owned_plan_id)
    })
    .await
    .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
    .and_then(|inner| inner)
    {
        Ok(plan) => plan,
        Err(err) => return error_response(err, ctx),
    };
    let platform = match plan.surface {
        ReproSurface::Android => "android",
        ReproSurface::Ios => "ios",
        ReproSurface::Web | ReproSurface::Gpui | ReproSurface::Api => {
            return crate::capability::unavailable_response_with_message(
                crate::capability::Capability::OncallRepro,
                crate::capability::Reason::UnsupportedPlatform,
                "Only android and ios repro plans run on a real QA lease.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let Some(db) = ctx.db else {
        return error_response(OncallError::qa_db_unavailable(), ctx);
    };
    let pinned_commit = match load_qa_bindings(ctx.db).await {
        Ok(b) => b
            .get(&plan.plan_id)
            .and_then(|binding| binding.get("commitSha"))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string),
        Err(err) => return error_response(err, ctx),
    };
    let resolved = match pinned_commit {
        Some(sha) => Some(sha),
        None if plan.target_ref.trim().is_empty() || plan.target_ref.trim().starts_with('-') => {
            None
        }
        None => {
            let project_db = Arc::clone(db);
            let lookup_project_id = project_id.clone();
            let project_path = match tokio::task::spawn_blocking(move || {
                project_db.get_project(&lookup_project_id)
            })
            .await
            .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
            .and_then(|inner| inner.map_err(OncallError::from_db))
            {
                Ok(project) => PathBuf::from(project.path),
                Err(err) => return error_response(err, ctx),
            };
            crate::routes_batch3::derived_sessions::git_resolve_commit(
                &project_path,
                &plan.target_ref,
            )
            .await
        }
    };
    let Some(commit_sha) = resolved else {
        return error_response(
            OncallError::conflict(
                "repro_ref_unresolved",
                "The repro targetRef could not be resolved to a commit in the project repository.",
            ),
            ctx,
        );
    };
    let dispatch = OncallReproDispatch {
        plan_id: plan.plan_id.clone(),
        project_id,
        platform: platform.to_string(),
        commit_sha,
        suite_version: plan.evidence_receipt.spec_sha256.clone(),
        target_node_id: node_id,
        approved_by,
        approved_by_kind,
        force_reassign,
    };
    let dispatch_db = Arc::clone(db);
    let res = tokio::task::spawn_blocking(move || {
        let _held = guard;
        dispatch_db.dispatch_oncall_repro_attempt(&dispatch)
    })
    .await
    .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
    .and_then(|inner| inner.map_err(OncallError::from_db));

    match res {
        Ok(binding) => {
            let view = OncallReproPlanView::from_binding(plan, Some(&binding));
            json_response_opts(
                StatusCode::OK,
                &json!({ "plan": view, "lease": sanitize_binding(&binding) }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => error_response(err, ctx),
    }
}

fn approver_label_and_kind(actor: &str) -> Option<(String, String)> {
    if actor.starts_with("desktop_owner:") {
        return Some(("local-human".to_string(), "desktop_owner".to_string()));
    }
    actor.strip_prefix("ssh_attach:").map(|label| {
        let clean = redact_and_bound_text(label, 120).0;
        let shown = if clean.is_empty() {
            "ssh-attach".to_string()
        } else {
            format!("ssh-attach:{clean}")
        };
        (shown, "ssh_attach".to_string())
    })
}

async fn handle_cleanup_repro_run(
    plan_id: &str,
    ctx: &OncallReproContext<'_>,
) -> Response<Full<Bytes>> {
    if !is_owner_approval_actor(ctx.actor) {
        return error_response(
            OncallError::forbidden(
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may clean up repro plans.",
            ),
            ctx,
        );
    }
    if !is_valid_plan_id(plan_id) {
        return error_response(
            OncallError::bad_request("invalid_plan_id", "Invalid repro plan identifier."),
            ctx,
        );
    }
    if ctx.body.len() > MAX_INCIDENT_TEXT_BYTES {
        return error_response(
            OncallError::bad_request("payload_too_large", "Cleanup payload is too large."),
            ctx,
        );
    }
    let reason = if ctx.body.is_empty() {
        None
    } else {
        let req: ReproCleanupRequest = match serde_json::from_slice(ctx.body) {
            Ok(parsed) => parsed,
            Err(_) => {
                return error_response(
                    OncallError::bad_request("invalid_json", "Request body must be valid JSON."),
                    ctx,
                );
            }
        };
        req.reason
            .map(|raw| redact_and_bound_text(&raw, MAX_REASON_CHARS).0)
            .filter(|s| !s.is_empty())
    };

    let Some(close_db) = ctx.db.map(Arc::clone) else {
        return error_response(OncallError::qa_db_unavailable(), ctx);
    };
    let guard = lock_for_data_dir(ctx.data_dir).lock_owned().await;
    let data_dir = ctx.data_dir.to_path_buf();
    let owned_plan_id = plan_id.to_string();
    let res = tokio::task::spawn_blocking(move || {
        let _held = guard;
        cleanup_plan_run(&data_dir, &owned_plan_id, reason, |id| {
            close_db
                .close_oncall_repro_request(id)
                .map_err(OncallError::from_db)
        })
    })
    .await
    .map_err(|err| OncallError::internal("task_join_failed", err.to_string()))
    .and_then(|inner| inner);

    match res {
        Ok((updated, binding)) => {
            let receipt = updated.cleanup_receipt.clone();
            let view = OncallReproPlanView::from_binding(updated, binding.as_ref());
            json_response_opts(
                StatusCode::OK,
                &json!({ "plan": view, "cleanupReceipt": receipt }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => error_response(err, ctx),
    }
}

fn load_plan_for_dispatch(data_dir: &Path, plan_id: &str) -> Result<OncallReproPlan, OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    let Some(mut plan) = runs
        .iter()
        .position(|r| r.plan_id == plan_id)
        .map(|idx| runs.swap_remove(idx))
    else {
        return Err(OncallError::not_found(
            "plan_not_found",
            format!("Repro plan '{plan_id}' was not found."),
        ));
    };
    sanitize_loaded_plan(&mut plan);
    if plan.approval_status != ReproApprovalStatus::ApprovedForSandbox {
        return Err(OncallError::conflict(
            "repro_not_approved",
            "Repro plan must be owner-approved before claiming a QA execution lease.",
        ));
    }
    if plan.cleanup_receipt.is_some() {
        return Err(OncallError::conflict(
            "plan_already_cleaned",
            "Cleaned repro plan cannot claim a new execution lease.",
        ));
    }
    Ok(plan)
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
        || trimmed.starts_with('.')
        || trimmed.starts_with('^')
        || trimmed.starts_with('~')
        || trimmed.ends_with('/')
        || trimmed.ends_with('.')
        || trimmed.ends_with(".lock")
        || trimmed.ends_with('~')
        || trimmed.ends_with('^')
        || trimmed.contains("..")
        || trimmed.contains("//")
        || trimmed.contains("@{")
        || trimmed.contains('\\')
        || trimmed.contains("~~")
        || trimmed.contains("^^")
    {
        return Err("git ref contains forbidden syntax");
    }
    for component in trimmed.split('/') {
        if component.is_empty() || component.starts_with('.') || component.ends_with(".lock") {
            return Err("git ref contains invalid path component");
        }
    }
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'~' | b'^'));
    if !valid_chars {
        return Err("git ref contains disallowed characters");
    }
    Ok(trimmed.to_string())
}

fn is_blocked_ssrf_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback() {
        return false;
    }
    let [a, b, _, _] = ip.octets();
    ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (a == 100 && (64..=127).contains(&b))
}

fn is_blocked_ssrf_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() {
        return false;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_blocked_ssrf_ipv4(mapped);
    }
    let seg0 = ip.segments()[0];
    ip.is_unspecified()
        || ip.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00
        || (seg0 & 0xffc0) == 0xfe80
}

fn is_blocked_ssrf_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(v4) => is_blocked_ssrf_ipv4(*v4),
        Host::Ipv6(v6) => is_blocked_ssrf_ipv6(*v6),
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower == "localhost" {
                return false;
            }
            if let Ok(ip) = lower.parse::<IpAddr>() {
                return match ip {
                    IpAddr::V4(v4) => is_blocked_ssrf_ipv4(v4),
                    IpAddr::V6(v6) => is_blocked_ssrf_ipv6(v6),
                };
            }
            lower == "metadata.google.internal"
                || lower == "metadata.goog"
                || lower.ends_with(".internal")
                || lower.ends_with(".local")
                || lower.ends_with(".localhost")
        }
    }
}

fn validate_and_redact_target_url(
    raw: Option<String>,
) -> Result<(Option<String>, bool), OncallError> {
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
    let Some(host) = parsed.host() else {
        return Err(OncallError::bad_request(
            "invalid_target_url",
            "targetUrl must include a valid host.",
        ));
    };
    if is_blocked_ssrf_host(&host) {
        return Err(OncallError::bad_request(
            "invalid_target_url",
            "Private, link-local, metadata, and internal hosts are not allowed in targetUrl.",
        ));
    }
    let url_redacted = redact_url_value(&raw_url);
    let fully_redacted = redact_sensitive_text_untruncated(&url_redacted);
    let changed = fully_redacted != raw_url;
    Ok((Some(truncate_chars(&fully_redacted, 512)), changed))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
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

fn sanitize_loaded_plan(plan: &mut OncallReproPlan) {
    plan.title = redact_and_bound_text(&plan.title, MAX_TITLE_CHARS).0;
    plan.incident_summary = redact_and_bound_text(&plan.incident_summary, MAX_SUMMARY_CHARS).0;
    plan.affected_route = plan
        .affected_route
        .as_deref()
        .map(|s| redact_and_bound_text(s, 256).0)
        .filter(|s| !s.is_empty());
    plan.target_url = plan
        .target_url
        .as_deref()
        .map(|s| redact_and_bound_text(&redact_url_value(s), 512).0)
        .filter(|s| !s.is_empty());
    plan.decision_reason = plan
        .decision_reason
        .as_deref()
        .map(|s| redact_and_bound_text(s, MAX_REASON_CHARS).0)
        .filter(|s| !s.is_empty());
    for step in &mut plan.steps {
        step.title = redact_and_bound_text(&step.title, MAX_TITLE_CHARS).0;
        step.action_summary = redact_and_bound_text(&step.action_summary, MAX_SUMMARY_CHARS).0;
    }
    if let Some(receipt) = &mut plan.cleanup_receipt {
        receipt.reason = receipt
            .reason
            .as_deref()
            .map(|s| redact_and_bound_text(s, MAX_REASON_CHARS).0)
            .filter(|s| !s.is_empty());
    }
}

fn build_repro_plan(req: ReproPlanRequest) -> Result<OncallReproPlan, OncallError> {
    if req.inactive == Some(true)
        || req.signal_state.as_deref().is_some_and(|st| {
            matches!(
                st.trim().to_ascii_lowercase().as_str(),
                "inactive" | "resolved" | "muted" | "suppressed"
            )
        })
    {
        return Err(OncallError::conflict(
            "inactive_incident_signal",
            "Inactive or muted incident signals do not create repro plans.",
        ));
    }
    let dedupe_key = match req.dedupe_key {
        None => None,
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_DEDUPE_KEY_CHARS {
                return Err(OncallError::bad_request(
                    "invalid_dedupe_key",
                    "dedupeKey must be 1..=128 safe ASCII characters.",
                ));
            }
            let (clean, _) = redact_and_bound_text(trimmed, MAX_DEDUPE_KEY_CHARS);
            if clean.is_empty() || !is_valid_safe_identifier(&clean, MAX_DEDUPE_KEY_CHARS) {
                return Err(OncallError::bad_request(
                    "invalid_dedupe_key",
                    "dedupeKey must be 1..=128 safe ASCII characters.",
                ));
            }
            Some(clean)
        }
    };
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

    let signals = parse_incident_signals(
        &combined_text,
        affected_route.as_deref(),
        &explicit_selectors,
    );
    let surface = req
        .surface
        .unwrap_or_else(|| infer_surface(&combined_text, &signals));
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
    let plan_id = format!("repro-{short_hash}");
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
            "readonly_plan_spec_generated".to_string(),
        ],
        unverified_scope: vec![
            "live_sandbox_execution_not_run".to_string(),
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
        dedupe_key,
        cleanup_receipt: None,
    })
}

fn derive_title_from_summary(summary: &str, error_log: &str) -> String {
    let source = if !summary.is_empty() {
        summary
    } else {
        error_log
    };
    let first_line = source.lines().next().unwrap_or("On-call incident").trim();
    truncate_chars(first_line, 96)
}

fn strip_redaction_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("[REDACTED") {
        let start = cursor + rel;
        out.push_str(&text[cursor..start]);
        if let Some(close_rel) = text[start..].find(']') {
            cursor = start + close_rel + 1;
            out.push(' ');
        } else {
            out.push_str(&text[start..]);
            return out;
        }
    }
    out.push_str(&text[cursor..]);
    out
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

    let cleaned_for_scan = strip_redaction_markers(text);
    let lower = cleaned_for_scan.to_ascii_lowercase();
    for code in [
        400u16, 401, 403, 404, 408, 409, 422, 429, 500, 502, 503, 504,
    ] {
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

    for raw_token in cleaned_for_scan.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | '`'
            )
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
        if !token.starts_with("sha256:")
            && is_commit_sha_token(token)
            && candidate_refs.len() < MAX_SIGNALS_PER_KIND
        {
            candidate_refs.insert(token.to_string());
        }
    }

    let journey_hints = [
        ("bot", "bot_chat"),
        ("봇", "bot_chat"),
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
        http_statuses: http_statuses
            .into_iter()
            .take(MAX_SIGNALS_PER_KIND)
            .collect(),
        error_classes: error_classes
            .into_iter()
            .take(MAX_SIGNALS_PER_KIND)
            .collect(),
        routes: routes.into_iter().take(MAX_ROUTES).collect(),
        selectors: selectors.into_iter().take(MAX_SELECTORS).collect(),
        candidate_refs: candidate_refs
            .into_iter()
            .take(MAX_SIGNALS_PER_KIND)
            .collect(),
        feature_map_journeys: journeys.into_iter().take(MAX_SIGNALS_PER_KIND).collect(),
    }
}

fn floor_char_boundary_idx(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary_idx(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn contains_status_token(lower_text: &str, code: &str) -> bool {
    let bytes = lower_text.as_bytes();
    let needle = code.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = lower_text.get(start..).and_then(|slice| slice.find(code)) {
        let pos = start + rel;
        let end = pos + needle.len();
        let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            let ctx_start = floor_char_boundary_idx(lower_text, pos.saturating_sub(24));
            let ctx_end = ceil_char_boundary_idx(lower_text, end.saturating_add(24));
            if let Some(ctx) = lower_text.get(ctx_start..ctx_end)
                && (ctx.contains("http")
                    || ctx.contains("status")
                    || ctx.contains("error")
                    || ctx.contains("code")
                    || ctx.contains("returned")
                    || ctx.contains("got")
                    || ctx.contains("오류")
                    || ctx.contains("상태")
                    || ctx.contains("응답"))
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
    while let Some(rel) = lower_text.get(start..).and_then(|slice| slice.find(word)) {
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
    if signals
        .selectors
        .iter()
        .any(|s| s.starts_with("android-tag:"))
    {
        return ReproSurface::Android;
    }
    if signals.selectors.iter().any(|s| s.starts_with("testid:")) {
        return ReproSurface::Web;
    }
    let cleaned = strip_redaction_markers(text);
    let lower = cleaned.to_ascii_lowercase();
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
        || signals
            .error_classes
            .iter()
            .any(|e| e == "RustPanic" || e == "OutOfMemory")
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

fn journey_display_label(journey: &str) -> &'static str {
    match journey {
        "home_projects" => "홈·프로젝트",
        "bot_chat" => "1:1 봇 대화",
        "group_room" => "그룹 대화",
        "approvals_estop" => "사람 승인·전체 정지",
        "qa_pane" => "QA 화면",
        "settings_pairing" => "설정·기기 연결",
        "health_studio" => "건강 스튜디오",
        _ => "일반 화면",
    }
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
    let journey_label = signals
        .feature_map_journeys
        .iter()
        .map(|j| journey_display_label(j))
        .collect::<Vec<_>>()
        .join(", ");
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
            action_summary: "격리된 임시 홈과 별도 포트에서 사전 진단을 실행해 서버와 실행 환경이 정상인지 확인합니다."
                .to_string(),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 15,
        },
        ReproStepSpec {
            step_index: 2,
            id: "feature_map_selector_check".to_string(),
            title: "화면 요소·경로 정합성 검증".to_string(),
            tool: "feature-map".to_string(),
            target_ref: Some(target_ref.to_string()),
            action_summary: format!(
                "관련 사용자 흐름({journey_label})의 대상 경로({probe_target})와 화면 식별자가 현재 코드와 일치하는지 확인합니다."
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
                "격리 환경에서 기준 커밋({baseline_ref})의 {probe_target} 경로를 읽기 전용으로 확인하고 화면과 진단 로그를 수집합니다."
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
                "같은 입력과 화면 크기로 비교 대상({target_ref})의 {probe_target} 경로를 읽기 전용으로 재현하고 콘솔·응답 오류를 수집합니다."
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
                "{baseline_ref}와 {target_ref}의 화면·DOM·상태 코드를 비교해 회귀 여부를 정리합니다(시크릿 마스킹 필수)."
            ),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 30,
        },
        ReproStepSpec {
            step_index: 6,
            id: "seal_evidence_receipt".to_string(),
            title: "관찰 증거 리포트 정리".to_string(),
            tool: "evidence-receipt".to_string(),
            target_ref: None,
            action_summary: "직접 확인한 범위와 아직 확인하지 못한 범위를 나누어 증거 리포트로 남깁니다(완료 판정이나 PR 머지 승인을 대신하지 않음)."
                .to_string(),
            read_only: true,
            requires_approval: true,
            max_duration_sec: 10,
        },
    ];

    if !signals.selectors.is_empty() && steps.len() < MAX_REPRO_STEPS {
        steps.insert(
            4,
            ReproStepSpec {
                step_index: 5,
                id: "selector_targeted_capture".to_string(),
                title: "식별된 화면 요소 레이아웃·상태 점검".to_string(),
                tool: probe_tool.to_string(),
                target_ref: Some(target_ref.to_string()),
                action_summary: format!(
                    "장애 보고에서 추출한 화면 요소 {}개의 표시 상태, 잘림, 오버플로를 읽기 전용으로 측정합니다.",
                    signals.selectors.len()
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
        OncallError::internal(
            "repro_store_read_failed",
            format!("Failed to read store: {err}"),
        )
    })?;
    let store: PersistedReproStore = serde_json::from_str(&raw).map_err(|err| {
        OncallError::internal(
            "repro_store_corrupt",
            format!("Corrupt on-call repro store: {err}"),
        )
    })?;
    if store.schema_version != ONCALL_REPRO_SCHEMA_VERSION {
        return Err(OncallError::internal(
            "repro_store_schema_mismatch",
            "Unsupported on-call repro store schema version.",
        ));
    }
    Ok(store.runs)
}

fn save_repro_runs(data_dir: &Path, runs: &[OncallReproPlan]) -> Result<(), OncallError> {
    let dir = data_dir.join(ONCALL_SUBDIR);
    fs::create_dir_all(&dir).map_err(|err| {
        OncallError::internal(
            "repro_store_mkdir_failed",
            format!("Failed to create dir: {err}"),
        )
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
    let tmp = dir.join(format!(
        ".{REPRO_RUNS_FILE}.{}.tmp",
        Uuid::new_v4().simple()
    ));
    fs::write(&tmp, format!("{encoded}\n")).map_err(|err| {
        OncallError::internal(
            "repro_store_write_failed",
            format!("Failed to write tmp: {err}"),
        )
    })?;
    fs::rename(&tmp, &target).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        OncallError::internal(
            "repro_store_rename_failed",
            format!("Failed to commit store: {err}"),
        )
    })
}

fn plan_artifacts_dir(data_dir: &Path, plan_id: &str) -> Result<PathBuf, OncallError> {
    if !is_valid_plan_id(plan_id) {
        return Err(OncallError::bad_request(
            "invalid_plan_id",
            "Invalid repro plan identifier.",
        ));
    }
    Ok(data_dir
        .join(ONCALL_SUBDIR)
        .join(ONCALL_ARTIFACTS_SUBDIR)
        .join(plan_id))
}

fn remove_plan_artifacts_dir(data_dir: &Path, plan_id: &str) -> Result<usize, OncallError> {
    let dir = plan_artifacts_dir(data_dir, plan_id)?;
    let meta = match fs::symlink_metadata(&dir) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => {
            return Err(OncallError::internal(
                "repro_cleanup_failed",
                format!("Failed to inspect plan artifacts: {err}"),
            ));
        }
    };
    if meta.file_type().is_symlink() {
        return Err(OncallError::conflict(
            "repro_artifact_symlink_rejected",
            "Refusing to traverse symlinked repro artifact path.",
        ));
    }
    if meta.file_type().is_dir() {
        let count = count_dir_entries(&dir);
        fs::remove_dir_all(&dir).map_err(|err| {
            OncallError::internal(
                "repro_cleanup_failed",
                format!("Failed to clean up plan artifacts: {err}"),
            )
        })?;
        Ok(count)
    } else {
        fs::remove_file(&dir).map_err(|err| {
            OncallError::internal(
                "repro_cleanup_failed",
                format!("Failed to remove plan artifact file: {err}"),
            )
        })?;
        Ok(1)
    }
}

fn count_dir_entries(dir: &Path) -> usize {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0usize;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            total = total.saturating_add(count_dir_entries(&path));
        } else {
            total = total.saturating_add(1);
        }
    }
    total
}

struct PlanGuards<'a> {
    protected: &'a HashSet<String>,
    reserved: &'a HashSet<String>,
}

fn persist_new_plan(
    data_dir: &Path,
    plan: OncallReproPlan,
    guards: &PlanGuards<'_>,
) -> Result<(OncallReproPlan, bool, Option<String>), OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    for existing in &mut runs {
        sanitize_loaded_plan(existing);
    }
    if let Some(existing) = runs.iter().find(|r| {
        if r.cleanup_receipt.is_some() {
            return false;
        }
        match (plan.dedupe_key.as_deref(), r.dedupe_key.as_deref()) {
            (Some(k1), Some(k2)) => k1 == k2,
            (Some(_), None) | (None, Some(_)) => false,
            (None, None) => r.evidence_receipt.spec_sha256 == plan.evidence_receipt.spec_sha256,
        }
    }) {
        return Ok((existing.clone(), true, None));
    }
    let mut evicted_plan_id: Option<String> = None;
    if runs.len() >= MAX_REPRO_RUNS_STORED {
        let evict_idx = runs
            .iter()
            .rposition(|r| {
                (r.cleanup_receipt.is_some() || r.approval_status == ReproApprovalStatus::Rejected)
                    && !guards.protected.contains(&r.plan_id)
            })
            .or_else(|| {
                runs.iter().rposition(|r| {
                    r.approval_status != ReproApprovalStatus::AwaitingOwnerApproval
                        && !guards.protected.contains(&r.plan_id)
                })
            });
        if let Some(idx) = evict_idx {
            let evicted = runs.remove(idx);
            evicted_plan_id = Some(evicted.plan_id);
        } else {
            return Err(OncallError::conflict(
                "repro_queue_full",
                "Maximum number of protected repro plans reached; complete, clean up, or decide existing plans first.",
            ));
        }
    }
    let mut stored = plan;
    if runs.iter().any(|r| r.plan_id == stored.plan_id) || guards.reserved.contains(&stored.plan_id)
    {
        let suffix = &Uuid::new_v4().simple().to_string()[..8];
        stored.plan_id = format!("{}-{suffix}", stored.plan_id);
    }
    let created = stored.clone();
    runs.insert(0, stored);
    save_repro_runs(data_dir, &runs)?;
    if let Some(evicted_id) = evicted_plan_id.as_deref() {
        let _ = remove_plan_artifacts_dir(data_dir, evicted_id);
    }
    Ok((created, false, evicted_plan_id))
}

fn apply_plan_decision(
    data_dir: &Path,
    plan_id: &str,
    target_status: ReproApprovalStatus,
    actor: String,
    reason: Option<String>,
) -> Result<OncallReproPlan, OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    for existing in &mut runs {
        sanitize_loaded_plan(existing);
    }
    let Some(entry) = runs.iter_mut().find(|r| r.plan_id == plan_id) else {
        return Err(OncallError::not_found(
            "plan_not_found",
            format!("Repro plan '{plan_id}' was not found."),
        ));
    };
    if entry.cleanup_receipt.is_some() {
        return Err(OncallError::conflict(
            "plan_already_cleaned",
            format!("Repro plan '{plan_id}' has already been cleaned up."),
        ));
    }
    if entry.approval_status != ReproApprovalStatus::AwaitingOwnerApproval {
        return Err(OncallError::conflict(
            "already_decided",
            format!("Repro plan '{plan_id}' has already been decided."),
        ));
    }
    let now = Utc::now().to_rfc3339();
    entry.approval_status = target_status;
    entry.decision_actor = if actor.is_empty() {
        Some("desktop_owner:local".to_string())
    } else {
        Some(actor)
    };
    entry.decision_reason = reason;
    entry.decided_at = Some(now.clone());
    entry.updated_at = now;
    let updated = entry.clone();
    verify_plan_clean_of_secrets(&updated)?;
    save_repro_runs(data_dir, &runs)?;
    if target_status == ReproApprovalStatus::Rejected {
        let _ = remove_plan_artifacts_dir(data_dir, plan_id);
    }
    Ok(updated)
}

fn cleanup_plan_run(
    data_dir: &Path,
    plan_id: &str,
    reason: Option<String>,
    close_qa_request: impl FnOnce(&str) -> Result<Option<serde_json::Value>, OncallError>,
) -> Result<(OncallReproPlan, Option<serde_json::Value>), OncallError> {
    let mut runs = load_repro_runs(data_dir)?;
    for existing in &mut runs {
        sanitize_loaded_plan(existing);
    }
    let Some(entry) = runs.iter_mut().find(|r| r.plan_id == plan_id) else {
        return Err(OncallError::not_found(
            "plan_not_found",
            format!("Repro plan '{plan_id}' was not found."),
        ));
    };
    let binding = close_qa_request(plan_id)?.map(|b| sanitize_binding(&b));
    let artifacts_removed = remove_plan_artifacts_dir(data_dir, plan_id)?;
    if entry.cleanup_receipt.is_some() {
        return Ok((entry.clone(), binding));
    }
    let now = Utc::now().to_rfc3339();
    let text = |key: &str| {
        binding
            .as_ref()
            .and_then(|b| b.get(key))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string)
    };
    entry.cleanup_receipt = Some(ReproCleanupReceipt {
        cleaned_at: now.clone(),
        reason: reason
            .map(|raw| redact_and_bound_text(&raw, MAX_REASON_CHARS).0)
            .filter(|s| !s.is_empty()),
        generation: binding
            .as_ref()
            .and_then(|b| b.get("generation"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
        device_id: text("deviceId"),
        execution_id: binding
            .as_ref()
            .filter(|b| {
                b.get("generation")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
                    > 0
            })
            .and_then(|b| b.get("executionId"))
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string),
        qa_request_id: text("requestId"),
        lease_state: text("leaseState"),
        artifacts_removed,
    });
    entry.updated_at = now;
    let updated = entry.clone();
    verify_plan_clean_of_secrets(&updated)?;
    save_repro_runs(data_dir, &runs)?;
    Ok((updated, binding))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_safe_git_ref_rejects_shell_injection_and_check_ref_format_violations() {
        assert!(validate_safe_git_ref("main").is_ok());
        assert!(validate_safe_git_ref("HEAD~1").is_ok());
        assert!(validate_safe_git_ref("feat/195-oncall_repro.v1").is_ok());
        assert!(validate_safe_git_ref("--exec=rm").is_err());
        assert!(validate_safe_git_ref("main..evil").is_err());
        assert!(validate_safe_git_ref("main;echo hi").is_err());
        assert!(validate_safe_git_ref("main$(whoami)").is_err());
        assert!(validate_safe_git_ref("branch.lock").is_err());
        assert!(validate_safe_git_ref("refs/.hidden").is_err());
        assert!(validate_safe_git_ref("^HEAD").is_err());
        assert!(validate_safe_git_ref("~1").is_err());
        assert!(validate_safe_git_ref("").is_err());
    }

    #[test]
    fn parse_incident_signals_handles_korean_utf8_boundaries_and_ignores_redaction_hashes() {
        let text =
            "가나다라마바사아자 503 오류 발생 [REDACTED sha256:9adbc1234567] commit 3d4212576";
        let signals =
            parse_incident_signals(text, Some("/bots"), &["testid:bots-page".to_string()]);
        assert!(signals.http_statuses.contains(&503));
        assert!(signals.candidate_refs.contains(&"3d4212576".to_string()));
        assert!(!signals.candidate_refs.contains(&"9adbc1234567".to_string()));
        assert_eq!(infer_surface(text, &signals), ReproSurface::Web);
    }

    #[test]
    fn is_class_b_off_value_matches_exact_one_only() {
        assert!(is_class_b_off_value(Some("1")));
        assert!(is_class_b_off_value(Some(" 1 ")));
        assert!(!is_class_b_off_value(Some("true")));
        assert!(!is_class_b_off_value(Some("0")));
        assert!(!is_class_b_off_value(None));
    }

    #[test]
    fn ssrf_host_guard_blocks_metadata_and_private_networks_but_allows_loopback() {
        assert!(
            validate_and_redact_target_url(Some("http://127.0.0.1:4173/bots".to_string())).is_ok()
        );
        assert!(
            validate_and_redact_target_url(Some("http://localhost:3000/bots".to_string())).is_ok()
        );
        assert!(
            validate_and_redact_target_url(Some(
                "http://169.254.169.254/latest/meta-data/".to_string()
            ))
            .is_err()
        );
        assert!(validate_and_redact_target_url(Some("http://10.0.0.1/admin".to_string())).is_err());
        assert!(
            validate_and_redact_target_url(Some("https://service.internal/bots".to_string()))
                .is_err()
        );
    }

    fn no_guards(empty: &HashSet<String>) -> PlanGuards<'_> {
        PlanGuards {
            protected: empty,
            reserved: empty,
        }
    }

    fn dispatch_for(plan_id: &str) -> OncallReproDispatch {
        OncallReproDispatch {
            plan_id: plan_id.to_string(),
            project_id: "proj-1".to_string(),
            platform: "android".to_string(),
            commit_sha: "1234567890abcdef1234567890abcdef12345678".to_string(),
            suite_version: "a".repeat(64),
            target_node_id: "node-a".to_string(),
            approved_by: "local-human".to_string(),
            approved_by_kind: "desktop_owner".to_string(),
            force_reassign: false,
        }
    }

    async fn create_plan_through_handler(
        db: &Arc<DeskDb>,
        data_dir: &Path,
        title: &str,
    ) -> StatusCode {
        let body = serde_json::to_vec(&json!({
            "title": title,
            "incidentSummary": format!("503 failure for {title}"),
            "errorLog": "HTTP 503",
            "surface": "web",
            "dedupeKey": "k-next",
        }))
        .expect("encode body");
        let ctx = OncallReproContext {
            data_dir,
            db: Some(db),
            host_mode: HostMode::Normal,
            actor: "desktop_owner:local",
            raw_query: None,
            body: &body,
            csp_host: None,
            skip_csp: true,
            class_b_off: false,
        };
        handle_create_repro_plan(&ctx).await.status()
    }

    #[tokio::test]
    async fn creating_a_plan_closes_repro_requests_whose_plan_was_evicted_earlier() {
        let data_dir = unit_temp_dir("orphan-sweep");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.register_qa_node(&json!({
            "nodeId": "node-a",
            "sessionId": "sess-node-a",
            "platforms": ["android"],
            "projectIds": ["proj-1"],
            "simulators": [{ "platform": "android", "udidOrAvd": "emu-a" }]
        }))
        .expect("register node");

        let kept = sample_plan("Kept incident", Some("k-kept"));
        let kept_id = kept.plan_id.clone();
        let none = HashSet::new();
        persist_new_plan(&data_dir, kept, &no_guards(&none)).expect("persist kept plan");
        db.dispatch_oncall_repro_attempt(&dispatch_for(&kept_id))
            .expect("dispatch kept plan");
        db.dispatch_oncall_repro_attempt(&dispatch_for("plan-evicted-earlier"))
            .expect("dispatch plan that is no longer stored");

        assert_eq!(
            create_plan_through_handler(&db, &data_dir, "Next incident").await,
            StatusCode::CREATED
        );

        let bindings = db.oncall_repro_bindings().expect("bindings");
        assert_eq!(
            bindings["plan-evicted-earlier"]["requestState"], "closed",
            "creating a plan must close the request whose plan is gone"
        );
        assert_eq!(
            bindings["plan-evicted-earlier"]["attemptState"],
            "cancelled"
        );
        assert_eq!(
            bindings[&kept_id]["requestState"], "approved",
            "a request whose plan is still stored must stay open"
        );
        assert!(
            close_orphaned_repro_requests(&db, &data_dir)
                .expect("second sweep")
                .is_empty(),
            "a closed orphan is not closed again"
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn plan_id_held_by_a_qa_request_is_never_reused_after_eviction() {
        let data_dir = unit_temp_dir("reserved-plan-id");
        let first = sample_plan("Reserved id incident", Some("k-reserved"));
        let reused_id = first.plan_id.clone();
        let none = HashSet::new();
        let reserved: HashSet<String> = [reused_id.clone()].into_iter().collect();
        let (stored, dup, _) = persist_new_plan(
            &data_dir,
            first,
            &PlanGuards {
                protected: &none,
                reserved: &reserved,
            },
        )
        .expect("persist with reserved id");
        assert!(!dup);
        assert_ne!(stored.plan_id, reused_id);
        assert!(stored.plan_id.starts_with(&reused_id));
        let _ = fs::remove_dir_all(&data_dir);
    }

    fn unit_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-oncall-unit-{label}-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).expect("mkdir unit temp");
        dir
    }

    fn sample_plan(title: &str, dedupe_key: Option<&str>) -> OncallReproPlan {
        build_repro_plan(ReproPlanRequest {
            title: Some(title.to_string()),
            incident_summary: Some(format!("503 failure for {title}")),
            error_log: Some("HTTP 503".to_string()),
            stack_trace: None,
            surface: Some(ReproSurface::Web),
            baseline_ref: None,
            target_ref: None,
            affected_route: None,
            target_url: None,
            selectors: None,
            dedupe_key: dedupe_key.map(ToString::to_string),
            inactive: None,
            signal_state: None,
        })
        .expect("build sample plan")
    }

    #[test]
    fn dedupe_key_rejects_overlong_values_and_keeps_distinct_explicit_keys_separate() {
        let overlong = "a".repeat(MAX_DEDUPE_KEY_CHARS + 1);
        let err = build_repro_plan(ReproPlanRequest {
            title: Some("Overlong dedupe".to_string()),
            incident_summary: Some("HTTP 500".to_string()),
            error_log: None,
            stack_trace: None,
            surface: None,
            baseline_ref: None,
            target_ref: None,
            affected_route: None,
            target_url: None,
            selectors: None,
            dedupe_key: Some(overlong),
            inactive: None,
            signal_state: None,
        })
        .expect_err("overlong dedupeKey must be rejected");
        assert_eq!(err.code, "invalid_dedupe_key");

        let data_dir = unit_temp_dir("distinct-dedupe");
        let plan_a = sample_plan("Same spec incident", Some("explicit-key-a"));
        let plan_b = sample_plan("Same spec incident", Some("explicit-key-b"));
        assert_eq!(
            plan_a.evidence_receipt.spec_sha256,
            plan_b.evidence_receipt.spec_sha256
        );
        let none = HashSet::new();
        let (stored_a, dup_a, _) =
            persist_new_plan(&data_dir, plan_a, &no_guards(&none)).expect("store a");
        let (stored_b, dup_b, _) =
            persist_new_plan(&data_dir, plan_b, &no_guards(&none)).expect("store b");
        assert!(!dup_a);
        assert!(!dup_b);
        assert_ne!(stored_a.plan_id, stored_b.plan_id);
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn legacy_file_lease_fields_are_ignored_and_never_rewritten_and_cleanup_blocks_decision() {
        let data_dir = unit_temp_dir("legacy-lease-ignored");
        let (created, _, _) = persist_new_plan(
            &data_dir,
            sample_plan("Cleanup guard", Some("k-clean")),
            &no_guards(&HashSet::new()),
        )
        .expect("persist");
        let secret = "sk-ant-api03-ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ";
        let store_path = repro_store_path(&data_dir);
        let mut legacy: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&store_path).expect("read store"))
                .expect("parse store");
        legacy["runs"][0]["leaseGeneration"] = json!(3);
        legacy["runs"][0]["activeLease"] = json!({
            "leaseId": "lease-legacy-g3",
            "generation": 3,
            "deviceId": "dev-legacy",
            "executionId": "exec-legacy",
            "claimedAt": Utc::now().to_rfc3339(),
            "expiresAtMs": Utc::now().timestamp_millis() + 600_000,
            "status": "active",
            "reassignReason": format!("reason {secret}")
        });
        legacy["runs"][0]["executionResult"] = json!({ "summary": format!("summary {secret}") });
        fs::write(
            &store_path,
            serde_json::to_string(&legacy).expect("encode legacy"),
        )
        .expect("write legacy store");

        let loaded = load_repro_runs(&data_dir).expect("legacy store must still load");
        assert_eq!(loaded.len(), 1);
        let view = OncallReproPlanView::from_binding(loaded[0].clone(), None);
        assert_eq!(view.lease_generation, 0);
        assert!(view.active_lease.is_none());
        assert!(view.execution_result.is_none());

        let (cleaned, binding) = cleanup_plan_run(
            &data_dir,
            &created.plan_id,
            Some(format!("cleanup {secret}")),
            |_| Ok(None),
        )
        .expect("cleanup");
        assert!(binding.is_none());
        assert_eq!(
            cleaned.cleanup_receipt.as_ref().map(|r| r.generation),
            Some(0)
        );
        let rewritten = fs::read_to_string(&store_path).expect("read rewritten store");
        assert!(!rewritten.contains(secret));
        assert!(!rewritten.contains("activeLease"));
        assert!(!rewritten.contains("leaseGeneration"));
        assert!(!rewritten.contains("executionResult"));

        let dec_err = apply_plan_decision(
            &data_dir,
            &created.plan_id,
            ReproApprovalStatus::ApprovedForSandbox,
            "owner".to_string(),
            None,
        )
        .expect_err("cleaned plan must reject decision");
        assert_eq!(dec_err.code, "plan_already_cleaned");
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[cfg(unix)]
    #[test]
    fn remove_plan_artifacts_dir_rejects_symlink_and_count_does_not_traverse_symlink() {
        use std::os::unix::fs::symlink;

        let root = unit_temp_dir("symlink-guard");
        let data_dir = root.join("data");
        let outside = root.join("outside");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("keep.txt"), "do-not-delete").expect("write keep");

        let artifacts_root = data_dir.join("oncall-repro/artifacts");
        fs::create_dir_all(&artifacts_root).expect("mkdir artifacts root");
        symlink(&outside, artifacts_root.join("plan-sym")).expect("symlink plan dir");

        let err = remove_plan_artifacts_dir(&data_dir, "plan-sym")
            .expect_err("symlinked artifact root must be rejected");
        assert_eq!(err.code, "repro_artifact_symlink_rejected");
        assert!(outside.join("keep.txt").is_file());

        let nested_dir = artifacts_root.join("plan-nested");
        fs::create_dir_all(&nested_dir).expect("mkdir nested");
        fs::write(nested_dir.join("a.txt"), "ok").expect("write a");
        symlink(&outside, nested_dir.join("link-out")).expect("symlink nested dir");
        assert_eq!(count_dir_entries(&nested_dir), 2);
        let removed = remove_plan_artifacts_dir(&data_dir, "plan-nested").expect("remove nested");
        assert_eq!(removed, 2);
        assert!(outside.join("keep.txt").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn queue_eviction_protects_active_leases_evicts_cleaned_pending_and_enforces_full_guard() {
        let data_dir = unit_temp_dir("queue-eviction-100-plus-1");
        let mut initial_runs = Vec::with_capacity(MAX_REPRO_RUNS_STORED);
        for idx in 0..MAX_REPRO_RUNS_STORED {
            let mut p = sample_plan(&format!("incident-{idx}"), Some(&format!("k-{idx}")));
            p.plan_id = format!("plan-{idx:03}");
            initial_runs.push(p);
        }

        let active_plan_id = initial_runs[MAX_REPRO_RUNS_STORED - 1].plan_id.clone();
        initial_runs[MAX_REPRO_RUNS_STORED - 1].approval_status =
            ReproApprovalStatus::ApprovedForSandbox;
        let protected: HashSet<String> = [active_plan_id.clone()].into_iter().collect();
        let none = HashSet::new();
        let guards = PlanGuards {
            protected: &protected,
            reserved: &none,
        };
        let active_art_dir = plan_artifacts_dir(&data_dir, &active_plan_id).expect("art dir");
        fs::create_dir_all(&active_art_dir).expect("mkdir active art");
        fs::write(active_art_dir.join("active.log"), "running").expect("write active art");

        let evictable_plan_id = initial_runs[MAX_REPRO_RUNS_STORED - 2].plan_id.clone();
        initial_runs[MAX_REPRO_RUNS_STORED - 2].approval_status = ReproApprovalStatus::Rejected;
        let evictable_art_dir =
            plan_artifacts_dir(&data_dir, &evictable_plan_id).expect("evict art");
        fs::create_dir_all(&evictable_art_dir).expect("mkdir evict art");
        fs::write(evictable_art_dir.join("stale.log"), "stale").expect("write stale art");
        save_repro_runs(&data_dir, &initial_runs).expect("save 100 runs");

        let (inserted_101, dup_101, evicted_101) = persist_new_plan(
            &data_dir,
            sample_plan("incident-101", Some("k-101")),
            &guards,
        )
        .expect("101st plan must evict rejected plan while protecting active lease");
        assert!(!dup_101);
        assert_eq!(evicted_101.as_deref(), Some(evictable_plan_id.as_str()));
        assert!(active_art_dir.join("active.log").is_file());
        assert!(!evictable_art_dir.exists());
        let after_101 = load_repro_runs(&data_dir).expect("reload");
        assert_eq!(after_101.len(), MAX_REPRO_RUNS_STORED);
        assert!(after_101.iter().any(|r| r.plan_id == active_plan_id));
        assert!(after_101.iter().any(|r| r.plan_id == inserted_101.plan_id));
        assert!(!after_101.iter().any(|r| r.plan_id == evictable_plan_id));

        let full_err = persist_new_plan(
            &data_dir,
            sample_plan("incident-102", Some("k-102")),
            &guards,
        )
        .expect_err("all 100 plans are now pending or active-leased; must return queue full");
        assert_eq!(full_err.code, "repro_queue_full");
        assert!(active_art_dir.join("active.log").is_file());
        let after_full = load_repro_runs(&data_dir).expect("reload after full");
        assert_eq!(after_full.len(), MAX_REPRO_RUNS_STORED);
        assert!(after_full.iter().any(|r| r.plan_id == active_plan_id));

        let cleaned_pending_id = "plan-000";
        cleanup_plan_run(
            &data_dir,
            cleaned_pending_id,
            Some("obsolete pending".to_string()),
            |_| Ok(None),
        )
        .expect("clean pending plan");
        let (inserted_after_clean, dup_after_clean, _) = persist_new_plan(
            &data_dir,
            sample_plan("incident-103", Some("k-103")),
            &guards,
        )
        .expect("cleaned pending plan must be evictable");
        assert!(!dup_after_clean);
        let after_clean_evict = load_repro_runs(&data_dir).expect("reload after cleaned evict");
        assert_eq!(after_clean_evict.len(), MAX_REPRO_RUNS_STORED);
        assert!(
            after_clean_evict
                .iter()
                .any(|r| r.plan_id == inserted_after_clean.plan_id)
        );
        assert!(
            !after_clean_evict
                .iter()
                .any(|r| r.plan_id == cleaned_pending_id)
        );

        let _ = fs::remove_dir_all(&data_dir);
    }
}
