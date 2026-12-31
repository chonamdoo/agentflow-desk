use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DbError;
use af_desk_db::remote_trust::{
    RecordRemoteWorkLeaseEvidenceInput, RemoteApprovedPlanRow, RemoteLeaseExecutor,
    RemoteWorkLeaseEvidenceRow, RemoteWorkLeaseRow, SubmitRemoteWorkLeaseResultInput,
};
use af_protocol::hybrid_worker::{
    ChunkedEvidenceHeader, CloudWebTaskLease, EvidenceUploadReservation, FixedCloudExecutor,
    HYBRID_QA_IS_AF_RUN_DONE, OwnerApprovedCloudPlan, OwnerApprovedPlan, SignedCloudCapabilities,
    SignedWorkerCapabilities, WorkerCapabilityTag, WorkerTaskLease,
    parse_qa_completion_payload_strict, validate_lower_sha256,
};
use af_protocol::validate_remote_identifier;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::{IngressMode, tokens_equal};
use crate::capability::{Capability, Reason, unavailable_response_with_message};
use crate::config::HostMode;
use crate::encrypted_remote_ingress::{
    ENCRYPTED_REMOTE_DISABLED_CODE, EncryptedRemoteSessionHub, REMOTE_SCOPE_CLOUD_WEB_CHECK,
    REMOTE_SCOPE_QA_NODE, REMOTE_SCOPE_WORKER_BUILD, RemoteIngressError, VerifiedRemoteSession,
    check_host_mode_for_tunnel_request,
};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::swarm_scope_core::{normalize_scope_pattern, overlaps_on_tracked_tree};

type HttpResult = Result<(), Box<Response<Full<Bytes>>>>;
type ErrTriple = (StatusCode, &'static str, String);

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssueLeaseRequest {
    project_id: String,
    session_id: String,
    #[serde(default)]
    plan: Option<OwnerApprovedPlan>,
    lease: WorkerTaskLease,
    #[serde(default)]
    owned_paths: Vec<String>,
    #[serde(default)]
    required_capabilities: Vec<WorkerCapabilityTag>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssueCloudLeaseRequest {
    project_id: String,
    session_id: String,
    #[serde(default)]
    plan: Option<OwnerApprovedCloudPlan>,
    lease: CloudWebTaskLease,
    #[serde(default)]
    owned_paths: Vec<String>,
    #[serde(default)]
    required_capabilities: Vec<WorkerCapabilityTag>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerHeartbeatRequest {
    #[serde(default)]
    node_id: Option<String>,
    #[serde(default = "default_true")]
    online: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkerEvidenceRequest {
    #[serde(default)]
    reservation: Option<EvidenceUploadReservation>,
    #[serde(default)]
    chunk_header: Option<ChunkedEvidenceHeader>,
    #[serde(default)]
    commit_sha: Option<String>,
    #[serde(default)]
    bundle_sha256: Option<String>,
}

fn default_true() -> bool {
    true
}

fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn err_resp(
    ctx: &Batch2Context<'_>,
    status: StatusCode,
    code: &str,
    message: &str,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, ctx.csp_host, ctx.skip_csp)
}

fn err_triple_resp(ctx: &Batch2Context<'_>, err: ErrTriple) -> Response<Full<Bytes>> {
    err_resp(ctx, err.0, err.1, &err.2)
}

fn db_err_to_triple(err: DbError) -> ErrTriple {
    match err {
        DbError::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message),
        DbError::Conflict { code, message } => (StatusCode::CONFLICT, code, message),
        DbError::Forbidden { code, message } => (StatusCode::FORBIDDEN, code, message),
        DbError::InvalidInput { code, message } => (StatusCode::BAD_REQUEST, code, message),
        DbError::Gone { code, message } => (StatusCode::GONE, code, message),
        DbError::InsufficientStorage { code, message } => {
            (StatusCode::INSUFFICIENT_STORAGE, code, message)
        }
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            other.to_string(),
        ),
    }
}

fn disabled_resp(ctx: &Batch2Context<'_>, is_owner: bool, message: &str) -> Response<Full<Bytes>> {
    if is_owner {
        unavailable_response_with_message(
            Capability::RemoteEncrypted,
            Reason::Disabled,
            message,
            ctx.csp_host,
            ctx.skip_csp,
        )
    } else {
        err_resp(
            ctx,
            StatusCode::SERVICE_UNAVAILABLE,
            ENCRYPTED_REMOTE_DISABLED_CODE,
            message,
        )
    }
}

fn remote_ingress_err_resp(
    ctx: &Batch2Context<'_>,
    err: RemoteIngressError,
    is_owner: bool,
) -> Response<Full<Bytes>> {
    match err {
        RemoteIngressError::Disabled => {
            disabled_resp(ctx, is_owner, "Encrypted remote ingress is disabled.")
        }
        RemoteIngressError::DeviceNotFound => err_resp(
            ctx,
            StatusCode::NOT_FOUND,
            "device_not_found",
            "Approved device not found.",
        ),
        RemoteIngressError::DeviceRevoked => err_resp(
            ctx,
            StatusCode::FORBIDDEN,
            "device_revoked",
            "Device has been revoked.",
        ),
        RemoteIngressError::HandshakeFailed(msg) => {
            let (status, code) = classify_handshake_error(&msg);
            err_resp(ctx, status, code, &msg)
        }
        other => other.into_response(ctx.skip_csp),
    }
}

fn classify_handshake_error(msg: &str) -> (StatusCode, &'static str) {
    if msg.contains("plan_not_found") {
        (StatusCode::NOT_FOUND, "plan_not_found")
    } else if msg.contains("lease_not_found") {
        (StatusCode::NOT_FOUND, "lease_not_found")
    } else if msg.contains("session_not_found") {
        (StatusCode::NOT_FOUND, "session_not_found")
    } else if msg.contains("host_not_found") {
        (StatusCode::NOT_FOUND, "not_found")
    } else if msg.contains("target_node_not_found") {
        (StatusCode::NOT_FOUND, "target_node_not_found")
    } else if msg.contains("lease_slot_unavailable") {
        (StatusCode::CONFLICT, "lease_slot_unavailable")
    } else if msg.contains("lease_slice_unavailable") {
        (StatusCode::CONFLICT, "lease_slice_unavailable")
    } else if msg.contains("lease_slice_stopped") {
        (StatusCode::CONFLICT, "lease_slice_stopped")
    } else if msg.contains("lease_attempt_sequence_invalid") {
        (StatusCode::CONFLICT, "lease_attempt_sequence_invalid")
    } else if msg.contains("plan_id_conflict") {
        (StatusCode::CONFLICT, "plan_id_conflict")
    } else if msg.contains("lease_id_conflict") {
        (StatusCode::CONFLICT, "lease_id_conflict")
    } else if msg.contains("plan_expired") {
        (StatusCode::GONE, "plan_expired")
    } else if msg.contains("lease_expired") {
        (StatusCode::CONFLICT, "lease_expired")
    } else if msg.contains("plan_revoked") {
        (StatusCode::FORBIDDEN, "plan_revoked")
    } else if msg.contains("estop_active") {
        (StatusCode::FORBIDDEN, "estop_active")
    } else if msg.contains("estop_epoch_mismatch") {
        (StatusCode::FORBIDDEN, "estop_epoch_mismatch")
    } else if msg.contains("self_approval_forbidden") {
        (StatusCode::FORBIDDEN, "self_approval_forbidden")
    } else if msg.contains("owner_scope_not_allowed") {
        (StatusCode::FORBIDDEN, "owner_scope_not_allowed")
    } else if msg.contains("owner_equals_host_forbidden") || msg.contains("OwnerEqualsPm") {
        (StatusCode::FORBIDDEN, "forbidden")
    } else if msg.contains("project_scope_denied")
        || msg.contains("plan_scope_mismatch")
        || msg.contains("ProjectMismatch")
    {
        (StatusCode::FORBIDDEN, "project_scope_denied")
    } else if msg.contains("SignatureInvalid")
        || msg.contains("CommitShaMismatch")
        || msg.contains("CommitMismatch")
        || msg.contains("PlanIdMismatch")
        || msg.contains("PlanShaMismatch")
        || msg.contains("ExecutorNotApproved")
        || msg.contains("LeaseExceedsPlanExpiry")
        || msg.contains("coordinator_host_mismatch")
        || msg.contains("host_key_epoch_mismatch")
        || msg.contains("executor_not_allowed_for_scope")
        || msg.contains("node_scope_not_executable")
        || msg.contains("executor_lane_mismatch")
    {
        (StatusCode::FORBIDDEN, "dual_signature_rejected")
    } else {
        (StatusCode::BAD_REQUEST, "invalid_request")
    }
}

fn require_hub(
    ctx: &Batch2Context<'_>,
    is_owner: bool,
) -> Result<Arc<std::sync::Mutex<EncryptedRemoteSessionHub>>, Box<Response<Full<Bytes>>>> {
    let Some(server) = ctx.server_state.as_ref() else {
        return Err(Box::new(disabled_resp(
            ctx,
            is_owner,
            "Remote work runtime is unavailable.",
        )));
    };
    let enabled = server
        .encrypted_remote_hub
        .lock()
        .map(|hub| hub.is_enabled())
        .unwrap_or(false);
    if !enabled {
        return Err(Box::new(disabled_resp(
            ctx,
            is_owner,
            "Encrypted remote ingress is disabled.",
        )));
    }
    Ok(Arc::clone(&server.encrypted_remote_hub))
}

fn is_owner_remote_work_route(method: &Method, rest: &str) -> bool {
    if matches!(
        (method, rest),
        (&Method::GET, "/status")
            | (&Method::GET, "/plans")
            | (&Method::POST, "/plans")
            | (&Method::POST, "/cloud-plans")
            | (&Method::POST, "/leases/sweep")
            | (&Method::GET, "/leases")
            | (&Method::POST, "/leases")
            | (&Method::POST, "/cloud-leases")
    ) {
        return true;
    }
    if let Some(sub) = rest.strip_prefix("/plans/")
        && let Some(plan_id) = sub.strip_suffix("/revoke")
        && !plan_id.is_empty()
        && !plan_id.contains('/')
        && *method == Method::POST
    {
        return true;
    }
    if let Some(sub) = rest.strip_prefix("/leases/") {
        if let Some(lease_id) = sub.strip_suffix("/stop")
            && !lease_id.is_empty()
            && !lease_id.contains('/')
            && *method == Method::POST
        {
            return true;
        }
        if !sub.is_empty() && !sub.contains('/') && *method == Method::GET {
            return true;
        }
    }
    false
}

fn check_host_mode(ctx: &Batch2Context<'_>, method: &Method, is_owner: bool) -> HttpResult {
    let mode: HostMode = ctx.host_state.current_mode();
    if let Err(err) = check_host_mode_for_tunnel_request(mode, method) {
        return Err(Box::new(remote_ingress_err_resp(ctx, err, is_owner)));
    }
    Ok(())
}

fn require_local_owner(ctx: &Batch2Context<'_>) -> HttpResult {
    if ctx.attach_session.is_some()
        || !matches!(ctx.ingress_mode, IngressMode::Local)
        || !ctx
            .bearer_token
            .is_some_and(|token| tokens_equal(token, ctx.install_token))
    {
        return Err(Box::new(err_resp(
            ctx,
            StatusCode::FORBIDDEN,
            "forbidden",
            "Remote work orchestration requires the canonical host install token on loopback.",
        )));
    }
    Ok(())
}

fn require_worker_session(
    ctx: &Batch2Context<'_>,
    expected_scope: &str,
) -> Result<VerifiedRemoteSession, Box<Response<Full<Bytes>>>> {
    let IngressMode::EncryptedRemote { session } = ctx.ingress_mode else {
        return Err(Box::new(err_resp(
            ctx,
            StatusCode::FORBIDDEN,
            "forbidden",
            "Worker endpoints require an authenticated encrypted-remote session.",
        )));
    };
    if session.permission_scope() != expected_scope {
        return Err(Box::new(err_resp(
            ctx,
            StatusCode::FORBIDDEN,
            "forbidden",
            "Session permission scope does not match this worker endpoint.",
        )));
    }
    Ok(session.clone())
}

fn validate_path_id<'a>(
    ctx: &Batch2Context<'_>,
    raw: &'a str,
    field: &'static str,
) -> Result<&'a str, Box<Response<Full<Bytes>>>> {
    if validate_remote_identifier(raw, field).is_err() {
        return Err(Box::new(err_resp(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_identifier",
            &format!("Invalid identifier: {field}"),
        )));
    }
    Ok(raw)
}

fn normalize_owned_paths(raw_paths: &[String]) -> Result<Vec<String>, ErrTriple> {
    if raw_paths.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "missing_owned_paths",
            "ownedPaths must contain at least one path or scope pattern.".to_owned(),
        ));
    }
    let mut normalized = BTreeSet::new();
    for raw in raw_paths {
        let pat = normalize_scope_pattern(raw).map_err(|reason| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_owned_path",
                format!("Invalid owned path pattern {raw:?}: {reason:?}"),
            )
        })?;
        normalized.insert(pat);
    }
    Ok(normalized.into_iter().collect())
}

fn resolve_owned_paths(
    db: &af_desk_db::DeskDb,
    project_id: &str,
    plan_id: &str,
    slice_id: &str,
    raw_paths: &[String],
) -> Result<Vec<String>, ErrTriple> {
    if !raw_paths.is_empty() {
        return normalize_owned_paths(raw_paths);
    }
    let slices = db
        .list_pm_plan_slices(project_id, plan_id)
        .map_err(db_err_to_triple)?;
    let from_slice = slices
        .into_iter()
        .find(|s| s.slice_id == slice_id)
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s.declared_owned_paths_json).ok())
        .unwrap_or_default();
    normalize_owned_paths(&from_slice)
}

fn check_db_scope_conflicts(
    db: &af_desk_db::DeskDb,
    host_id: &str,
    project_id: &str,
    candidate_lease_id: &str,
    candidate_paths: &[String],
    now_ms: u64,
) -> Result<(), ErrTriple> {
    db.sweep_expired_remote_work_leases(host_id, now_ms)
        .map_err(db_err_to_triple)?;
    let plans: BTreeMap<String, RemoteApprovedPlanRow> = db
        .list_remote_approved_plans(host_id)
        .map_err(db_err_to_triple)?
        .into_iter()
        .map(|p| (p.plan_id.clone(), p))
        .collect();
    let leases = db
        .list_remote_work_leases(host_id, None)
        .map_err(db_err_to_triple)?;
    for active in leases {
        if active.lease_id == candidate_lease_id
            || !matches!(active.state.as_str(), "leased" | "running")
        {
            continue;
        }
        let same_project = plans
            .get(&active.plan_id)
            .is_none_or(|p| p.project_id == project_id);
        if !same_project {
            continue;
        }
        if active.owned_paths.is_empty() {
            return Err((
                StatusCode::CONFLICT,
                "file_scope_conflict",
                format!(
                    "active lease {} has unknown owned paths; refusing overlapping dispatch",
                    active.lease_id
                ),
            ));
        }
        for cand in candidate_paths {
            for existing in &active.owned_paths {
                if overlaps_on_tracked_tree(cand, existing, &[]) {
                    return Err((
                        StatusCode::CONFLICT,
                        "file_scope_conflict",
                        format!(
                            "owned path {cand:?} conflicts with active lease {} path {existing:?}",
                            active.lease_id
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn executor_matches_scope(executor: RemoteLeaseExecutor, scope: &str) -> bool {
    match (scope, executor) {
        (REMOTE_SCOPE_QA_NODE, RemoteLeaseExecutor::Mac(exec)) => exec.is_qa_executor(),
        (REMOTE_SCOPE_WORKER_BUILD, RemoteLeaseExecutor::Mac(exec)) => {
            exec.is_worker_build_or_test_executor()
        }
        (
            REMOTE_SCOPE_CLOUD_WEB_CHECK,
            RemoteLeaseExecutor::Cloud(FixedCloudExecutor::CloudWebE2e),
        ) => true,
        _ => false,
    }
}

fn verify_worker_device(
    db: &af_desk_db::DeskDb,
    host_id: &str,
    session: &VerifiedRemoteSession,
    now_ms: u64,
) -> Result<(), ErrTriple> {
    db.verify_remote_device_active(
        host_id,
        session.device_id(),
        session.device_key_epoch(),
        Some(session.permission_epoch()),
        now_ms,
    )
    .map(|_| ())
    .map_err(|err| match err {
        DbError::Forbidden { .. } | DbError::Gone { .. } | DbError::NotFound { .. } => (
            StatusCode::FORBIDDEN,
            "forbidden",
            "Remote worker authorization is no longer valid.".to_owned(),
        ),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            "Remote worker authorization could not be checked.".to_owned(),
        ),
    })
}

struct VisibleWorkerLeases {
    leases: Vec<RemoteWorkLeaseRow>,
    plans: BTreeMap<String, RemoteApprovedPlanRow>,
}

fn visible_worker_leases(
    db: &af_desk_db::DeskDb,
    host_id: &str,
    session: &VerifiedRemoteSession,
    now_ms: u64,
) -> Result<VisibleWorkerLeases, ErrTriple> {
    verify_worker_device(db, host_id, session, now_ms)?;
    db.sweep_expired_remote_work_leases(host_id, now_ms)
        .map_err(db_err_to_triple)?;
    let plans: BTreeMap<_, _> = db
        .list_remote_approved_plans(host_id)
        .map_err(db_err_to_triple)?
        .into_iter()
        .filter(|plan| session.allows_project(&plan.project_id))
        .map(|plan| (plan.plan_id.clone(), plan))
        .collect();
    let leases = db
        .list_remote_work_leases(host_id, None)
        .map_err(db_err_to_triple)?
        .into_iter()
        .filter(|lease| {
            lease.target_node_id == session.device_id()
                && executor_matches_scope(lease.executor, session.permission_scope())
                && plans.contains_key(&lease.plan_id)
        })
        .collect();
    Ok(VisibleWorkerLeases { leases, plans })
}

fn verify_worker_lease_access(
    db: &af_desk_db::DeskDb,
    host_id: &str,
    lease_id: &str,
    session: &VerifiedRemoteSession,
    now_ms: u64,
) -> Result<(RemoteWorkLeaseRow, RemoteApprovedPlanRow), ErrTriple> {
    verify_worker_device(db, host_id, session, now_ms)?;
    let lease = db
        .get_remote_work_lease(host_id, lease_id)
        .map_err(db_err_to_triple)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                "lease_not_found",
                "Work lease not found.".to_owned(),
            )
        })?;
    if lease.target_node_id != session.device_id() {
        return Err((
            StatusCode::FORBIDDEN,
            "lease_node_mismatch",
            "Work lease is assigned to a different node.".to_owned(),
        ));
    }
    if !executor_matches_scope(lease.executor, session.permission_scope()) {
        return Err((
            StatusCode::FORBIDDEN,
            "forbidden",
            "Work lease executor lane does not match this worker endpoint.".to_owned(),
        ));
    }
    let plan = db
        .get_remote_approved_plan(host_id, &lease.plan_id)
        .map_err(db_err_to_triple)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                "plan_not_found",
                "Approved plan not found.".to_owned(),
            )
        })?;
    if !session.allows_project(&plan.project_id) {
        return Err((
            StatusCode::FORBIDDEN,
            "project_scope_denied",
            "Work lease project is outside session scope.".to_owned(),
        ));
    }
    Ok((lease, plan))
}

fn lease_json(
    lease: &RemoteWorkLeaseRow,
    plan: Option<&RemoteApprovedPlanRow>,
    evidence: Vec<RemoteWorkLeaseEvidenceRow>,
) -> Value {
    json!({
        "leaseId": lease.lease_id,
        "hostId": lease.host_id,
        "coordinatorHostId": lease.coordinator_host_id,
        "coordinatorKeyEpoch": lease.coordinator_key_epoch,
        "targetNodeId": lease.target_node_id,
        "requestId": lease.request_id,
        "platform": lease.platform,
        "attempt": lease.attempt,
        "planId": lease.plan_id,
        "planSha": lease.plan_sha,
        "projectId": plan.map(|p| p.project_id.as_str()),
        "sliceId": lease.slice_id,
        "executor": lease.executor.as_str(),
        "commitSha": lease.commit_sha,
        "bundleSha256": lease.bundle_sha256,
        "bundleMaxBytes": lease.bundle_max_bytes,
        "sessionId": lease.session_id,
        "issuedAtMs": lease.issued_at_ms,
        "expiresAtMs": lease.expires_at_ms,
        "state": lease.state,
        "stopRequested": lease.stop_requested,
        "resultResponseId": lease.result_response_id,
        "resultSha256": lease.result_sha256,
        "resultPassed": lease.result_passed,
        "resultRecordedAtMs": lease.result_recorded_at_ms,
        "terminalReason": lease.terminal_reason,
        "ownedPaths": lease.owned_paths,
        "evidence": evidence,
        "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
        "createdAtMs": lease.created_at_ms,
        "updatedAtMs": lease.updated_at_ms,
    })
}

pub(crate) fn is_qa_worker_heartbeat(ctx: &Batch2Context<'_>) -> bool {
    let IngressMode::EncryptedRemote { session } = ctx.ingress_mode else {
        return false;
    };
    if !ctx.body.is_empty() {
        let Ok(Value::Object(fields)) = serde_json::from_slice(ctx.body) else {
            return false;
        };
        if fields.contains_key("online") {
            return true;
        }
        if fields.keys().any(|key| key != "nodeId") {
            return false;
        }
    }
    ctx.server_state.as_ref().is_some_and(|server| {
        server
            .encrypted_remote_hub
            .lock()
            .is_ok_and(|hub| hub.get_worker_capability(session.device_id()).is_some())
    })
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/remote-work" || path.starts_with("/remote-work/") {
        return handle_owner_remote_work(method, path, ctx).await;
    }
    if path == "/workers" || path.starts_with("/workers/") {
        return handle_worker_lane(
            method,
            path,
            ctx,
            REMOTE_SCOPE_WORKER_BUILD,
            "/workers/jobs",
            false,
        )
        .await;
    }
    if path == "/cloud-web" || path.starts_with("/cloud-web/") {
        return handle_worker_lane(
            method,
            path,
            ctx,
            REMOTE_SCOPE_CLOUD_WEB_CHECK,
            "/cloud-web/jobs",
            true,
        )
        .await;
    }
    if path == "/qa-node/capabilities"
        || path == "/qa-node/status"
        || path == "/qa-node/heartbeat"
        || path == "/qa-node/leases"
        || path.starts_with("/qa-node/leases/")
    {
        return handle_worker_lane(
            method,
            path,
            ctx,
            REMOTE_SCOPE_QA_NODE,
            "/qa-node/leases",
            false,
        )
        .await;
    }
    None
}

async fn handle_owner_remote_work(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if let Err(resp) = require_local_owner(ctx) {
        return Some(*resp);
    }
    let rest = path.strip_prefix("/remote-work").unwrap_or("");
    if !is_owner_remote_work_route(method, rest) {
        return None;
    }
    if let Err(resp) = check_host_mode(ctx, method, true) {
        return Some(*resp);
    }
    let hub_arc = match require_hub(ctx, true) {
        Ok(h) => h,
        Err(resp) => return Some(*resp),
    };
    let now_ms = current_unix_ms();
    let b1 = ctx.as_batch1();

    if rest == "/status" && *method == Method::GET {
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
            let (host_id, host_key_epoch, enabled, workers, cloud_workers) = {
                let hub = hub_arc.lock().map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "hub_lock_poisoned",
                        "Remote work hub lock failed.".to_owned(),
                    )
                })?;
                (
                    hub.config().host_id.clone(),
                    hub.config().host_key_epoch,
                    hub.is_enabled(),
                    hub.list_worker_capabilities(),
                    hub.list_cloud_capabilities(),
                )
            };
            db.sweep_expired_remote_work_leases(&host_id, now_ms)
                .map_err(db_err_to_triple)?;
            let leases = db
                .list_remote_work_leases(&host_id, None)
                .map_err(db_err_to_triple)?;
            let worker_items: Vec<Value> = workers
                .into_iter()
                .map(|w| {
                    let online = w.is_online(now_ms);
                    json!({
                        "nodeId": w.node_id,
                        "role": w.role.as_str(),
                        "hostKeyEpoch": w.host_key_epoch,
                        "deviceKeyEpoch": w.device_key_epoch,
                        "permissionEpoch": w.permission_epoch,
                        "capabilities": w.capabilities,
                        "allowedExecutors": w.allowed_executors,
                        "online": online,
                        "lastHeartbeatMs": w.last_heartbeat_ms,
                        "expiresAtMs": w.expires_at_ms,
                    })
                })
                .collect();
            let cloud_items: Vec<Value> = cloud_workers
                .into_iter()
                .map(|w| {
                    let online = w.is_online(now_ms);
                    json!({
                        "nodeId": w.node_id,
                        "role": w.role.as_str(),
                        "hostKeyEpoch": w.host_key_epoch,
                        "deviceKeyEpoch": w.device_key_epoch,
                        "permissionEpoch": w.permission_epoch,
                        "capabilities": w.capabilities,
                        "allowedExecutors": w.allowed_executors,
                        "online": online,
                        "lastHeartbeatMs": w.last_heartbeat_ms,
                        "expiresAtMs": w.expires_at_ms,
                    })
                })
                .collect();
            let active_count = leases
                .iter()
                .filter(|l| matches!(l.state.as_str(), "leased" | "running"))
                .count();
            let unknown_count = leases.iter().filter(|l| l.state == "unknown").count();
            let queued_count = leases.iter().filter(|l| l.state == "queued").count();
            Ok(json!({
                "enabled": enabled,
                "hostId": host_id,
                "hostKeyEpoch": host_key_epoch,
                "workers": worker_items,
                "cloudWorkers": cloud_items,
                "leaseCounts": {
                    "total": leases.len(),
                    "active": active_count,
                    "queued": queued_count,
                    "unknown": unknown_count,
                },
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => err_triple_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to read remote work status.",
            ),
        });
    }

    if rest == "/plans" && *method == Method::GET {
        let host_id = match hub_arc.lock() {
            Ok(hub) => hub.config().host_id.clone(),
            Err(_) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hub_lock_poisoned",
                    "Remote work hub lock failed.",
                ));
            }
        };
        let res = run_db(ctx.db, move |db| db.list_remote_approved_plans(&host_id)).await;
        return Some(match res {
            Ok(plans) => json_response_opts(
                StatusCode::OK,
                &json!({ "plans": plans, "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if rest == "/plans" && *method == Method::POST {
        let plan: OwnerApprovedPlan = match serde_json::from_slice(ctx.body) {
            Ok(p) => p,
            Err(err) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_plan",
                    &err.to_string(),
                ));
            }
        };
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || {
            let hub = hub_arc
                .lock()
                .map_err(|_| RemoteIngressError::SessionClosed)?;
            hub.record_approved_plan_verified(&db, &plan, now_ms)
        })
        .await;
        return Some(match res {
            Ok(Ok(row)) => json_response_opts(
                StatusCode::CREATED,
                &json!({ "plan": row, "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(err)) => remote_ingress_err_resp(ctx, err, true),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to record approved plan.",
            ),
        });
    }

    if rest == "/cloud-plans" && *method == Method::POST {
        let plan: OwnerApprovedCloudPlan = match serde_json::from_slice(ctx.body) {
            Ok(p) => p,
            Err(err) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_plan",
                    &err.to_string(),
                ));
            }
        };
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || {
            let hub = hub_arc
                .lock()
                .map_err(|_| RemoteIngressError::SessionClosed)?;
            hub.record_approved_cloud_plan_verified(&db, &plan, now_ms)
        })
        .await;
        return Some(match res {
            Ok(Ok(row)) => json_response_opts(
                StatusCode::CREATED,
                &json!({ "plan": row, "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(err)) => remote_ingress_err_resp(ctx, err, true),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to record approved cloud plan.",
            ),
        });
    }

    if let Some(sub) = rest.strip_prefix("/plans/")
        && let Some(plan_id) = sub.strip_suffix("/revoke")
        && *method == Method::POST
    {
        let plan_id = match validate_path_id(ctx, plan_id, "planId") {
            Ok(id) => id.to_owned(),
            Err(resp) => return Some(*resp),
        };
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<RemoteApprovedPlanRow, DbError> {
            let host_id = {
                let hub = hub_arc.lock().map_err(|_| DbError::Conflict {
                    code: "hub_lock_poisoned",
                    message: "Remote work hub lock failed.".to_owned(),
                })?;
                hub.config().host_id.clone()
            };
            db.revoke_remote_approved_plan(&host_id, &plan_id, now_ms)
        })
        .await;
        return Some(match res {
            Ok(Ok(row)) => json_response_opts(
                StatusCode::OK,
                &json!({ "plan": row, "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(err)) => db_error_response(err, &b1),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to revoke plan.",
            ),
        });
    }

    if rest == "/leases/sweep" && *method == Method::POST {
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, DbError> {
            let host_id = {
                let hub = hub_arc.lock().map_err(|_| DbError::Conflict {
                    code: "hub_lock_poisoned",
                    message: "Remote work hub lock failed.".to_owned(),
                })?;
                hub.config().host_id.clone()
            };
            let report = db.sweep_expired_remote_work_leases(&host_id, now_ms)?;
            Ok(json!({
                "hostId": host_id,
                "requeued": report.requeued,
                "cancelled": report.cancelled,
                "markedUnknown": report.marked_unknown,
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => db_error_response(err, &b1),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to sweep expired leases.",
            ),
        });
    }

    if rest == "/leases" && *method == Method::GET {
        let query = parse_query_map(ctx.raw_query);
        let plan_filter = query.get("planId").filter(|s| !s.is_empty()).cloned();
        let session_filter = query.get("sessionId").filter(|s| !s.is_empty()).cloned();
        let project_filter = query.get("projectId").filter(|s| !s.is_empty()).cloned();
        let node_filter = query.get("nodeId").filter(|s| !s.is_empty()).cloned();
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, DbError> {
            let host_id = {
                let hub = hub_arc.lock().map_err(|_| DbError::Conflict {
                    code: "hub_lock_poisoned",
                    message: "Remote work hub lock failed.".to_owned(),
                })?;
                hub.config().host_id.clone()
            };
            db.sweep_expired_remote_work_leases(&host_id, now_ms)?;
            let plans: BTreeMap<String, RemoteApprovedPlanRow> = db
                .list_remote_approved_plans(&host_id)?
                .into_iter()
                .map(|p| (p.plan_id.clone(), p))
                .collect();
            let mut leases = db.list_remote_work_leases(&host_id, plan_filter.as_deref())?;
            if let Some(ref sid) = session_filter {
                leases.retain(|l| &l.session_id == sid);
            }
            if let Some(ref nid) = node_filter {
                leases.retain(|l| &l.target_node_id == nid);
            }
            if let Some(ref pid) = project_filter {
                leases.retain(|l| {
                    plans
                        .get(&l.plan_id)
                        .is_some_and(|plan| &plan.project_id == pid)
                });
            }
            let mut items = Vec::with_capacity(leases.len());
            for l in &leases {
                let ev = db.list_remote_work_lease_evidence(&host_id, &l.lease_id)?;
                items.push(lease_json(l, plans.get(&l.plan_id), ev));
            }
            Ok(json!({
                "hostId": host_id,
                "leases": items,
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => db_error_response(err, &b1),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to list leases.",
            ),
        });
    }

    if rest == "/leases" && *method == Method::POST {
        let req: IssueLeaseRequest = match serde_json::from_slice(ctx.body) {
            Ok(r) => r,
            Err(err) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_lease_request",
                    &err.to_string(),
                ));
            }
        };
        if validate_remote_identifier(&req.project_id, "projectId").is_err()
            || validate_remote_identifier(&req.session_id, "sessionId").is_err()
        {
            return Some(err_resp(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_identifier",
                "projectId and sessionId must be valid identifiers.",
            ));
        }
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, OwnerRemoteErr> {
            let owned_paths = resolve_owned_paths(
                &db,
                &req.project_id,
                &req.lease.plan_id,
                &req.lease.slice_id,
                &req.owned_paths,
            )
            .map_err(OwnerRemoteErr::Triple)?;
            let hub = hub_arc.lock().map_err(|_| {
                OwnerRemoteErr::Triple((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hub_lock_poisoned",
                    "Remote work hub lock failed.".to_owned(),
                ))
            })?;
            let host_id = hub.config().host_id.clone();
            hub.ensure_worker_eligible_for_lease(
                &db,
                &req.lease,
                &req.project_id,
                &req.required_capabilities,
                now_ms,
            )
            .map_err(OwnerRemoteErr::Triple)?;
            check_db_scope_conflicts(
                &db,
                &host_id,
                &req.project_id,
                &req.lease.lease_id,
                &owned_paths,
                now_ms,
            )
            .map_err(OwnerRemoteErr::Triple)?;

            let (plan_row, lease_row) = match req.plan.as_ref() {
                Some(plan) => hub
                    .record_approved_plan_and_issue_lease_with_paths_verified(
                        &db,
                        plan,
                        &req.lease,
                        &req.project_id,
                        &req.session_id,
                        &owned_paths,
                        now_ms,
                    )
                    .map_err(map_owner_remote_ingress_err)?,
                None => {
                    let lease_row = hub
                        .issue_lease_for_existing_plan_with_paths_verified(
                            &db,
                            &req.lease,
                            &req.project_id,
                            &req.session_id,
                            &owned_paths,
                            now_ms,
                        )
                        .map_err(map_owner_remote_ingress_err)?;
                    let plan_row = db
                        .get_remote_approved_plan(&host_id, &lease_row.plan_id)
                        .map_err(db_err_to_triple)
                        .map_err(OwnerRemoteErr::Triple)?
                        .ok_or_else(|| {
                            OwnerRemoteErr::Triple((
                                StatusCode::NOT_FOUND,
                                "plan_not_found",
                                "Approved plan not found.".to_owned(),
                            ))
                        })?;
                    (plan_row, lease_row)
                }
            };
            Ok(json!({
                "plan": plan_row,
                "lease": lease_json(&lease_row, Some(&plan_row), Vec::new()),
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => {
                json_response_opts(StatusCode::CREATED, &val, ctx.csp_host, ctx.skip_csp)
            }
            Ok(Err(err)) => owner_remote_err_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to issue work lease.",
            ),
        });
    }

    if rest == "/cloud-leases" && *method == Method::POST {
        let req: IssueCloudLeaseRequest = match serde_json::from_slice(ctx.body) {
            Ok(r) => r,
            Err(err) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_lease_request",
                    &err.to_string(),
                ));
            }
        };
        if validate_remote_identifier(&req.project_id, "projectId").is_err()
            || validate_remote_identifier(&req.session_id, "sessionId").is_err()
        {
            return Some(err_resp(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_identifier",
                "projectId and sessionId must be valid identifiers.",
            ));
        }
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, OwnerRemoteErr> {
            let owned_paths = resolve_owned_paths(
                &db,
                &req.project_id,
                &req.lease.plan_id,
                &req.lease.slice_id,
                &req.owned_paths,
            )
            .map_err(OwnerRemoteErr::Triple)?;
            let hub = hub_arc.lock().map_err(|_| {
                OwnerRemoteErr::Triple((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hub_lock_poisoned",
                    "Remote work hub lock failed.".to_owned(),
                ))
            })?;
            let host_id = hub.config().host_id.clone();
            hub.ensure_cloud_worker_eligible_for_lease(
                &db,
                &req.lease,
                &req.project_id,
                &req.required_capabilities,
                now_ms,
            )
            .map_err(OwnerRemoteErr::Triple)?;
            check_db_scope_conflicts(
                &db,
                &host_id,
                &req.project_id,
                &req.lease.lease_id,
                &owned_paths,
                now_ms,
            )
            .map_err(OwnerRemoteErr::Triple)?;

            let (plan_row, lease_row) = match req.plan.as_ref() {
                Some(plan) => hub
                    .record_approved_cloud_plan_and_issue_lease_verified(
                        &db,
                        plan,
                        &req.lease,
                        &req.project_id,
                        &req.session_id,
                        &owned_paths,
                        now_ms,
                    )
                    .map_err(map_owner_remote_ingress_err)?,
                None => {
                    let lease_row = hub
                        .issue_cloud_lease_for_existing_plan_verified(
                            &db,
                            &req.lease,
                            &req.project_id,
                            &req.session_id,
                            &owned_paths,
                            now_ms,
                        )
                        .map_err(map_owner_remote_ingress_err)?;
                    let plan_row = db
                        .get_remote_approved_plan(&host_id, &lease_row.plan_id)
                        .map_err(db_err_to_triple)
                        .map_err(OwnerRemoteErr::Triple)?
                        .ok_or_else(|| {
                            OwnerRemoteErr::Triple((
                                StatusCode::NOT_FOUND,
                                "plan_not_found",
                                "Approved plan not found.".to_owned(),
                            ))
                        })?;
                    (plan_row, lease_row)
                }
            };
            Ok(json!({
                "plan": plan_row,
                "lease": lease_json(&lease_row, Some(&plan_row), Vec::new()),
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => {
                json_response_opts(StatusCode::CREATED, &val, ctx.csp_host, ctx.skip_csp)
            }
            Ok(Err(err)) => owner_remote_err_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to issue cloud work lease.",
            ),
        });
    }

    if let Some(sub) = rest.strip_prefix("/leases/") {
        if let Some(lease_id) = sub.strip_suffix("/stop")
            && *method == Method::POST
        {
            let lease_id = match validate_path_id(ctx, lease_id, "leaseId") {
                Ok(id) => id.to_owned(),
                Err(resp) => return Some(*resp),
            };
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Value, DbError> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| DbError::Conflict {
                        code: "hub_lock_poisoned",
                        message: "Remote work hub lock failed.".to_owned(),
                    })?;
                    hub.config().host_id.clone()
                };
                let lease =
                    db.request_remote_work_lease_stop(&host_id, &lease_id, "host-owner", now_ms)?;
                let plan = db.get_remote_approved_plan(&host_id, &lease.plan_id)?;
                let ev = db.list_remote_work_lease_evidence(&host_id, &lease.lease_id)?;
                Ok(json!({
                    "lease": lease_json(&lease, plan.as_ref(), ev),
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            })
            .await;
            return Some(match res {
                Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => db_error_response(err, &b1),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to request lease stop.",
                ),
            });
        }
        if !sub.contains('/') && *method == Method::GET {
            let lease_id = match validate_path_id(ctx, sub, "leaseId") {
                Ok(id) => id.to_owned(),
                Err(resp) => return Some(*resp),
            };
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Option<Value>, DbError> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| DbError::Conflict {
                        code: "hub_lock_poisoned",
                        message: "Remote work hub lock failed.".to_owned(),
                    })?;
                    hub.config().host_id.clone()
                };
                let Some(lease) = db.get_remote_work_lease(&host_id, &lease_id)? else {
                    return Ok(None);
                };
                let plan = db.get_remote_approved_plan(&host_id, &lease.plan_id)?;
                let history = db.list_remote_work_lease_history(&host_id, &lease_id)?;
                let responses = db.list_remote_work_lease_responses(&host_id, &lease_id)?;
                let ev = db.list_remote_work_lease_evidence(&host_id, &lease.lease_id)?;
                Ok(Some(json!({
                    "lease": lease_json(&lease, plan.as_ref(), ev),
                    "plan": plan,
                    "history": history,
                    "responses": responses,
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                })))
            })
            .await;
            return Some(match res {
                Ok(Ok(Some(val))) => {
                    json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                }
                Ok(Ok(None)) => err_resp(
                    ctx,
                    StatusCode::NOT_FOUND,
                    "lease_not_found",
                    "Remote work lease not found.",
                ),
                Ok(Err(err)) => db_error_response(err, &b1),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to read remote work lease.",
                ),
            });
        }
    }

    None
}

async fn handle_worker_lane(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
    expected_scope: &str,
    lease_base_path: &str,
    is_cloud_lane: bool,
) -> Option<Response<Full<Bytes>>> {
    let session = match require_worker_session(ctx, expected_scope) {
        Ok(s) => s,
        Err(resp) => return Some(*resp),
    };
    if let Err(resp) = check_host_mode(ctx, method, false) {
        return Some(*resp);
    }
    let hub_arc = match require_hub(ctx, false) {
        Ok(h) => h,
        Err(resp) => return Some(*resp),
    };
    let now_ms = current_unix_ms();

    let is_register = (expected_scope == REMOTE_SCOPE_QA_NODE && path == "/qa-node/capabilities")
        || (expected_scope == REMOTE_SCOPE_WORKER_BUILD && path == "/workers/register")
        || (expected_scope == REMOTE_SCOPE_CLOUD_WEB_CHECK && path == "/cloud-web/capabilities");
    if is_register && *method == Method::POST {
        if is_cloud_lane {
            let caps: SignedCloudCapabilities = match serde_json::from_slice(ctx.body) {
                Ok(c) => c,
                Err(err) => {
                    return Some(err_resp(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_worker_capabilities",
                        &err.to_string(),
                    ));
                }
            };
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || {
                let mut hub = hub_arc.lock().map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "hub_lock_poisoned",
                        "Remote work hub lock failed.".to_owned(),
                    )
                })?;
                hub.register_cloud_capabilities(&db, &session, &caps, now_ms)
            })
            .await;
            return Some(match res {
                Ok(Ok(entry)) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "nodeId": entry.node_id,
                        "role": entry.role.as_str(),
                        "hostKeyEpoch": entry.host_key_epoch,
                        "capabilities": entry.capabilities,
                        "allowedExecutors": entry.allowed_executors,
                        "online": entry.is_online(now_ms),
                        "expiresAtMs": entry.expires_at_ms,
                        "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(Err(err)) => err_triple_resp(ctx, err),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to register cloud capabilities.",
                ),
            });
        }
        let caps: SignedWorkerCapabilities = match serde_json::from_slice(ctx.body) {
            Ok(c) => c,
            Err(err) => {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_worker_capabilities",
                    &err.to_string(),
                ));
            }
        };
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || {
            let mut hub = hub_arc.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hub_lock_poisoned",
                    "Remote work hub lock failed.".to_owned(),
                )
            })?;
            hub.register_worker_capabilities(&db, &session, &caps, now_ms)
        })
        .await;
        return Some(match res {
            Ok(Ok(entry)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "nodeId": entry.node_id,
                    "role": entry.role.as_str(),
                    "hostKeyEpoch": entry.host_key_epoch,
                    "capabilities": entry.capabilities,
                    "allowedExecutors": entry.allowed_executors,
                    "online": entry.is_online(now_ms),
                    "expiresAtMs": entry.expires_at_ms,
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(err)) => err_triple_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to register worker capabilities.",
            ),
        });
    }

    let is_heartbeat = (expected_scope == REMOTE_SCOPE_QA_NODE && path == "/qa-node/heartbeat")
        || (expected_scope == REMOTE_SCOPE_WORKER_BUILD && path == "/workers/heartbeat")
        || (expected_scope == REMOTE_SCOPE_CLOUD_WEB_CHECK && path == "/cloud-web/heartbeat");
    if is_heartbeat && *method == Method::POST {
        let req: WorkerHeartbeatRequest = if ctx.body.is_empty() {
            WorkerHeartbeatRequest {
                node_id: None,
                online: true,
            }
        } else {
            match serde_json::from_slice(ctx.body) {
                Ok(r) => r,
                Err(err) => {
                    return Some(err_resp(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_heartbeat",
                        &err.to_string(),
                    ));
                }
            }
        };
        if let Some(ref claimed) = req.node_id
            && claimed != session.device_id()
        {
            return Some(err_resp(
                ctx,
                StatusCode::FORBIDDEN,
                "worker_identity_mismatch",
                "Heartbeat nodeId must match authenticated device.",
            ));
        }
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
            let mut hub = hub_arc.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hub_lock_poisoned",
                    "Remote work hub lock failed.".to_owned(),
                )
            })?;
            if is_cloud_lane {
                let entry = hub.heartbeat_cloud_worker(&db, &session, req.online, now_ms)?;
                Ok(json!({
                    "nodeId": entry.node_id,
                    "online": entry.is_online(now_ms),
                    "lastHeartbeatMs": entry.last_heartbeat_ms,
                    "expiresAtMs": entry.expires_at_ms,
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            } else {
                let entry = hub.heartbeat_worker(&db, &session, req.online, now_ms)?;
                Ok(json!({
                    "nodeId": entry.node_id,
                    "online": entry.is_online(now_ms),
                    "lastHeartbeatMs": entry.last_heartbeat_ms,
                    "expiresAtMs": entry.expires_at_ms,
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            }
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => err_triple_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to update worker heartbeat.",
            ),
        });
    }

    let is_status = (expected_scope == REMOTE_SCOPE_QA_NODE && path == "/qa-node/status")
        || (expected_scope == REMOTE_SCOPE_WORKER_BUILD && path == "/workers/status")
        || (expected_scope == REMOTE_SCOPE_CLOUD_WEB_CHECK && path == "/cloud-web/status");
    if is_status && *method == Method::GET {
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
            let (host_id, registered, online, capabilities, allowed_executors) = {
                let hub = hub_arc.lock().map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "hub_lock_poisoned",
                        "Remote work hub lock failed.".to_owned(),
                    )
                })?;
                if is_cloud_lane {
                    let cap = hub.get_cloud_capability(session.device_id());
                    (
                        hub.config().host_id.clone(),
                        cap.is_some(),
                        cap.as_ref().is_some_and(|c| c.is_online(now_ms)),
                        cap.as_ref()
                            .and_then(|c| serde_json::to_value(&c.capabilities).ok()),
                        cap.as_ref()
                            .and_then(|c| serde_json::to_value(&c.allowed_executors).ok()),
                    )
                } else {
                    let cap = hub.get_worker_capability(session.device_id());
                    (
                        hub.config().host_id.clone(),
                        cap.is_some(),
                        cap.as_ref().is_some_and(|c| c.is_online(now_ms)),
                        cap.as_ref()
                            .and_then(|c| serde_json::to_value(&c.capabilities).ok()),
                        cap.as_ref()
                            .and_then(|c| serde_json::to_value(&c.allowed_executors).ok()),
                    )
                }
            };
            let active_leases = visible_worker_leases(&db, &host_id, &session, now_ms)?
                .leases
                .iter()
                .filter(|lease| matches!(lease.state.as_str(), "leased" | "running"))
                .count();
            Ok(json!({
                "hostId": host_id,
                "nodeId": session.device_id(),
                "registered": registered,
                "online": online,
                "capabilities": capabilities,
                "allowedExecutors": allowed_executors,
                "assignedLeaseCount": active_leases,
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => err_triple_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to read worker status.",
            ),
        });
    }

    if path == lease_base_path && *method == Method::GET {
        let db = Arc::clone(ctx.db);
        let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
            let host_id = {
                let hub = hub_arc.lock().map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "hub_lock_poisoned",
                        "Remote work hub lock failed.".to_owned(),
                    )
                })?;
                hub.config().host_id.clone()
            };
            let visible = visible_worker_leases(&db, &host_id, &session, now_ms)?;
            let mut items = Vec::with_capacity(visible.leases.len());
            for lease in &visible.leases {
                let ev = db
                    .list_remote_work_lease_evidence(&host_id, &lease.lease_id)
                    .map_err(db_err_to_triple)?;
                items.push(lease_json(lease, visible.plans.get(&lease.plan_id), ev));
            }
            Ok(json!({
                "hostId": host_id,
                "nodeId": session.device_id(),
                "leases": items,
                "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
            }))
        })
        .await;
        return Some(match res {
            Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Ok(Err(err)) => err_triple_resp(ctx, err),
            Err(_) => err_resp(
                ctx,
                StatusCode::INTERNAL_SERVER_ERROR,
                "task_failed",
                "Failed to list worker leases.",
            ),
        });
    }

    let prefix = format!("{lease_base_path}/");
    let Some(sub) = path.strip_prefix(&prefix) else {
        return None;
    };
    let mut parts = sub.split('/');
    let raw_lease_id = parts.next().unwrap_or("");
    let action = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let lease_id = match validate_path_id(ctx, raw_lease_id, "leaseId") {
        Ok(id) => id.to_owned(),
        Err(resp) => return Some(*resp),
    };

    match (action, method) {
        (None, &Method::GET) => {
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "hub_lock_poisoned",
                            "Remote work hub lock failed.".to_owned(),
                        )
                    })?;
                    hub.config().host_id.clone()
                };
                let (lease, plan) =
                    verify_worker_lease_access(&db, &host_id, &lease_id, &session, now_ms)?;
                let ev = db
                    .list_remote_work_lease_evidence(&host_id, &lease.lease_id)
                    .map_err(db_err_to_triple)?;
                Ok(json!({
                    "lease": lease_json(&lease, Some(&plan), ev),
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            })
            .await;
            Some(match res {
                Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => err_triple_resp(ctx, err),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to read lease.",
                ),
            })
        }
        (Some("ack"), &Method::POST) => {
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "hub_lock_poisoned",
                            "Remote work hub lock failed.".to_owned(),
                        )
                    })?;
                    hub.config().host_id.clone()
                };
                let (_existing, plan) =
                    verify_worker_lease_access(&db, &host_id, &lease_id, &session, now_ms)?;
                let lease = db
                    .start_remote_work_lease_with_clock(
                        &host_id,
                        &lease_id,
                        session.device_id(),
                        session.device_key_epoch(),
                        current_unix_ms,
                    )
                    .map_err(db_err_to_triple)?;
                let ev = db
                    .list_remote_work_lease_evidence(&host_id, &lease.lease_id)
                    .map_err(db_err_to_triple)?;
                Ok(json!({
                    "lease": lease_json(&lease, Some(&plan), ev),
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            })
            .await;
            Some(match res {
                Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => err_triple_resp(ctx, err),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to start work lease.",
                ),
            })
        }
        (Some("evidence" | "artifacts"), &Method::POST) => {
            let req: WorkerEvidenceRequest = match serde_json::from_slice(ctx.body) {
                Ok(r) => r,
                Err(err) => {
                    return Some(err_resp(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_evidence_request",
                        &err.to_string(),
                    ));
                }
            };
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "hub_lock_poisoned",
                            "Remote work hub lock failed.".to_owned(),
                        )
                    })?;
                    hub.config().host_id.clone()
                };
                let (lease, _plan) =
                    verify_worker_lease_access(&db, &host_id, &lease_id, &session, now_ms)?;
                if let Some(ref commit) = req.commit_sha
                    && commit != &lease.commit_sha
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "commit_sha_mismatch",
                        "Evidence commitSha does not match approved lease commitSha.".to_owned(),
                    ));
                }
                if let Some(ref bundle) = req.bundle_sha256
                    && bundle != &lease.bundle_sha256
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "bundle_sha_mismatch",
                        "Evidence bundleSha256 does not match approved lease bundleSha256."
                            .to_owned(),
                    ));
                }
                let evidence = match (req.reservation.as_ref(), req.chunk_header.as_ref()) {
                    (Some(resv), chunk_opt) => {
                        if resv.lease_id != lease_id
                            || resv.coordinator_host_id != host_id
                            || resv.node_id != session.device_id()
                            || resv.auth_session_id != session.connection_id()
                        {
                            return Err((
                                StatusCode::FORBIDDEN,
                                "evidence_binding_mismatch",
                                "Evidence reservation does not match active lease and session."
                                    .to_owned(),
                            ));
                        }
                        resv.validate_budgets().map_err(|e| {
                            (StatusCode::BAD_REQUEST, "invalid_request", e.to_string())
                        })?;
                        let mut file_sha = String::new();
                        let mut chunk_count = 1u32;
                        if let Some(ch) = chunk_opt {
                            ch.validate().map_err(|e| {
                                (
                                    StatusCode::BAD_REQUEST,
                                    "invalid_chunk_header",
                                    e.to_string(),
                                )
                            })?;
                            if ch.upload_id != resv.upload_id
                                || ch.lease_id != lease_id
                                || ch.coordinator_host_id != host_id
                                || ch.node_id != session.device_id()
                                || ch.auth_session_id != session.connection_id()
                                || ch.artifact_rel_path != resv.artifact_rel_path
                                || ch.total_file_bytes != resv.file_bytes
                            {
                                return Err((
                                    StatusCode::FORBIDDEN,
                                    "evidence_binding_mismatch",
                                    "Chunk header does not match evidence reservation.".to_owned(),
                                ));
                            }
                            file_sha = ch.file_sha256.clone();
                            chunk_count = ch.total_chunks;
                        }
                        if file_sha.is_empty() {
                            return Err((
                                StatusCode::BAD_REQUEST,
                                "missing_evidence_digest",
                                "Evidence reservation requires chunkHeader.fileSha256.".to_owned(),
                            ));
                        }
                        db.record_remote_work_lease_evidence_with_clock(
                            RecordRemoteWorkLeaseEvidenceInput {
                                host_id: &host_id,
                                lease_id: &lease_id,
                                upload_id: &resv.upload_id,
                                coordinator_host_id: &host_id,
                                auth_session_id: session.connection_id(),
                                node_id: session.device_id(),
                                node_key_epoch: session.device_key_epoch(),
                                artifact_rel_path: &resv.artifact_rel_path,
                                file_bytes: resv.file_bytes,
                                file_sha256: &file_sha,
                                chunk_count,
                                commit_sha: &lease.commit_sha,
                                bundle_sha256: &lease.bundle_sha256,
                                reservation_job_used_bytes: resv.job_used_bytes,
                                reservation_total_used_bytes: resv.total_used_bytes,
                                available_free_bytes: resv.available_free_bytes,
                                recorded_at_ms: now_ms,
                            },
                            current_unix_ms,
                        )
                        .map_err(db_err_to_triple)?
                    }
                    _ => {
                        return Err((
                            StatusCode::BAD_REQUEST,
                            "missing_evidence_reservation",
                            "Evidence upload requires reservation and chunkHeader.".to_owned(),
                        ));
                    }
                };
                Ok(json!({
                    "evidence": evidence,
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            })
            .await;
            Some(match res {
                Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => err_triple_resp(ctx, err),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to record lease evidence.",
                ),
            })
        }
        (Some(result_verb @ ("result" | "complete" | "fail")), &Method::POST) => {
            let body = match parse_json_body(ctx.body, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            if body.get("isAfRunDone").and_then(Value::as_bool) == Some(true) {
                return Some(err_resp(
                    ctx,
                    StatusCode::FORBIDDEN,
                    "qa_run_done_forbidden",
                    "Remote work lease result cannot assert run.done.",
                ));
            }
            if let Some(claimed_node) = body
                .get("nodeId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                && claimed_node != session.device_id()
            {
                return Some(err_resp(
                    ctx,
                    StatusCode::FORBIDDEN,
                    "worker_identity_mismatch",
                    "Result nodeId must match authenticated device.",
                ));
            }
            let Some(response_id) = body
                .get("responseId")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "missing_response_id",
                    "Result submission requires responseId.",
                ));
            };
            let Some(passed) = body.get("passed").and_then(Value::as_bool) else {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "missing_passed",
                    "Result submission requires boolean passed.",
                ));
            };
            if result_verb == "complete" && !passed {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_completion_state",
                    "complete endpoint requires passed=true.",
                ));
            }
            if result_verb == "fail" && passed {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_failure_state",
                    "fail endpoint requires passed=false.",
                ));
            }
            let qa_completion_raw = body.get("qaCompletion").map(Value::to_string);
            if is_cloud_lane && qa_completion_raw.is_some() {
                return Some(err_resp(
                    ctx,
                    StatusCode::FORBIDDEN,
                    "qa_completion_rejected",
                    "Cloud web check lease cannot submit Mac qaCompletion payload.",
                ));
            }
            let parsed_qa = match qa_completion_raw.as_deref() {
                Some(raw) => match parse_qa_completion_payload_strict(raw) {
                    Ok(payload) => Some(payload),
                    Err(err) => {
                        return Some(err_resp(
                            ctx,
                            StatusCode::FORBIDDEN,
                            "qa_completion_rejected",
                            &err.to_string(),
                        ));
                    }
                },
                None => None,
            };
            let result_sha256 = body
                .get("resultSha256")
                .or_else(|| body.get("evidenceSha256"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| parsed_qa.as_ref().map(|p| p.evidence_sha256.clone()));
            let Some(result_sha256) = result_sha256 else {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "missing_result_sha256",
                    "Result submission requires lowercase resultSha256 or evidenceSha256.",
                ));
            };
            if validate_lower_sha256(&result_sha256, "resultSha256").is_err() {
                return Some(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_digest",
                    "resultSha256 must be lowercase 64-hex sha256.",
                ));
            }
            let claimed_commit = body
                .get("commitSha")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let claimed_bundle = body
                .get("bundleSha256")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let claimed_session = body
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let db = Arc::clone(ctx.db);
            let res = tokio::task::spawn_blocking(move || -> Result<Value, ErrTriple> {
                let host_id = {
                    let hub = hub_arc.lock().map_err(|_| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "hub_lock_poisoned",
                            "Remote work hub lock failed.".to_owned(),
                        )
                    })?;
                    hub.config().host_id.clone()
                };
                let (existing, plan) =
                    verify_worker_lease_access(&db, &host_id, &lease_id, &session, now_ms)?;
                if let Some(ref commit) = claimed_commit
                    && commit != &existing.commit_sha
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "commit_sha_mismatch",
                        "Result commitSha does not match approved lease commitSha.".to_owned(),
                    ));
                }
                if let Some(ref bundle) = claimed_bundle
                    && bundle != &existing.bundle_sha256
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "bundle_sha_mismatch",
                        "Result bundleSha256 does not match approved lease bundleSha256."
                            .to_owned(),
                    ));
                }
                if let Some(ref sid) = claimed_session
                    && sid != &existing.session_id
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "lease_session_mismatch",
                        "Result sessionId does not match lease origin session.".to_owned(),
                    ));
                }
                if let Some(ref qa) = parsed_qa {
                    let RemoteLeaseExecutor::Mac(mac_exec) = existing.executor else {
                        return Err((
                            StatusCode::FORBIDDEN,
                            "qa_completion_rejected",
                            "Cloud web check lease cannot submit Mac qaCompletion payload."
                                .to_owned(),
                        ));
                    };
                    if qa.lease_id != lease_id
                        || qa.node_id != session.device_id()
                        || qa.executor != mac_exec
                        || qa.evidence_sha256 != result_sha256
                        || qa.passed != passed
                    {
                        return Err((
                            StatusCode::FORBIDDEN,
                            "qa_completion_mismatch",
                            "qaCompletion payload does not match lease or result fields."
                                .to_owned(),
                        ));
                    }
                }
                let expected_session = existing.session_id.clone();
                let outcome = db
                    .submit_remote_work_lease_result_with_clock(
                        SubmitRemoteWorkLeaseResultInput {
                            host_id: &host_id,
                            lease_id: &lease_id,
                            expected_session_id: &expected_session,
                            node_id: session.device_id(),
                            node_key_epoch: session.device_key_epoch(),
                            response_id: &response_id,
                            result_sha256: &result_sha256,
                            passed,
                            is_af_run_done: false,
                            now_ms,
                        },
                        current_unix_ms,
                    )
                    .map_err(db_err_to_triple)?;
                let ev = db
                    .list_remote_work_lease_evidence(&host_id, &lease_id)
                    .map_err(db_err_to_triple)?;
                Ok(json!({
                    "disposition": outcome.disposition,
                    "eventSeq": outcome.event_seq,
                    "evidenceCount": ev.len(),
                    "lease": lease_json(&outcome.lease, Some(&plan), ev),
                    "isAfRunDone": HYBRID_QA_IS_AF_RUN_DONE,
                }))
            })
            .await;
            Some(match res {
                Ok(Ok(val)) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => err_triple_resp(ctx, err),
                Err(_) => err_resp(
                    ctx,
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "task_failed",
                    "Failed to submit work lease result.",
                ),
            })
        }
        _ => None,
    }
}

enum OwnerRemoteErr {
    Triple(ErrTriple),
    Disabled,
}

fn owner_remote_err_resp(ctx: &Batch2Context<'_>, err: OwnerRemoteErr) -> Response<Full<Bytes>> {
    match err {
        OwnerRemoteErr::Triple(triple) => err_triple_resp(ctx, triple),
        OwnerRemoteErr::Disabled => {
            disabled_resp(ctx, true, "Encrypted remote ingress is disabled.")
        }
    }
}

fn map_owner_remote_ingress_err(err: RemoteIngressError) -> OwnerRemoteErr {
    match err {
        RemoteIngressError::Disabled => OwnerRemoteErr::Disabled,
        RemoteIngressError::DeviceNotFound => OwnerRemoteErr::Triple((
            StatusCode::NOT_FOUND,
            "device_not_found",
            "Approved device not found.".to_owned(),
        )),
        RemoteIngressError::DeviceRevoked => OwnerRemoteErr::Triple((
            StatusCode::FORBIDDEN,
            "device_revoked",
            "Device has been revoked.".to_owned(),
        )),
        RemoteIngressError::HandshakeFailed(msg) => {
            let (status, code) = classify_handshake_error(&msg);
            OwnerRemoteErr::Triple((status, code, msg))
        }
        other => OwnerRemoteErr::Triple((StatusCode::FORBIDDEN, "forbidden", other.message())),
    }
}
