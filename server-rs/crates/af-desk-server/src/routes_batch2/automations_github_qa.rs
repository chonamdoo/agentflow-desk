use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::projection::{ProjectionPrShaLookup, ProjectionReader};
use af_desk_db::write::{QaArtifactInput, is_valid_qa_commit_sha, new_uuid, sha256_lower_hex};
use af_desk_db::{
    AutomationRecord, AutomationRunRecord, CreateQaRequestOutcome, DbError, DeskDb,
    validate_usage_budget, validate_usage_percent, validate_usage_price,
};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, HeaderName};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use url::{Host, Url};

use crate::approved_recall::{RecallProjectScope, recall_scope_unverified};
use crate::artifact_security::{
    RasterImageKind, content_disposition_header, safe_inline_content_type,
    validate_artifact_upload, with_sandboxed_artifact_headers,
};
use crate::auth::{IngressMode, tokens_equal};
use crate::disk_guard::DiskGuard;
use crate::features::read_api::registry::Registry;
pub use crate::http_primitives::is_forbidden_ip;
pub use crate::http_primitives::validate_ssrf_remote_image_url;
pub use crate::mobile_project_scope::{default_project_in_scope, keep_automation_in_scope};
use crate::qa_browser::{QaBrowserManager, routes as qa_routes};
use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
use crate::routes_batch2::{
    Batch2Context, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE, parse_json_body,
    parse_json_body_or_empty_obj,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const MAX_QA_ARTIFACT_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_QA_JOB_ARTIFACTS_BYTES: u64 = 200 * 1024 * 1024;
pub const MAX_QA_TOTAL_ARTIFACTS_BYTES: u64 = 5 * 1024 * 1024 * 1024;

const QA_ARTIFACT_MAX_FILE_ENV: &str = "AFDESK_QA_ARTIFACT_MAX_FILE_BYTES";
const QA_ARTIFACT_MAX_JOB_ENV: &str = "AFDESK_QA_ARTIFACT_MAX_JOB_BYTES";
const QA_ARTIFACT_MAX_TOTAL_ENV: &str = "AFDESK_QA_ARTIFACT_MAX_TOTAL_BYTES";

pub const MAX_REMOTE_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_REMOTE_IMAGE_URL_LEN: usize = 2_048;
const MAX_REMOTE_IMAGE_REDIRECTS: usize = 3;

fn qa_artifact_response_content_type(artifact_id: &str, bytes: &[u8]) -> (&'static str, bool) {
    if let Some(kind) = RasterImageKind::from_filename(artifact_id) {
        return safe_inline_content_type(kind.mime_type(), bytes);
    }
    let lower = artifact_id.trim().to_ascii_lowercase();
    if lower.ends_with(".json") && serde_json::from_slice::<Value>(bytes).is_ok() {
        return ("application/json; charset=utf-8", false);
    }
    if (lower.ends_with(".txt")
        || lower.ends_with(".log")
        || lower.ends_with(".md")
        || lower.ends_with(".csv"))
        && std::str::from_utf8(bytes).is_ok()
    {
        return ("text/plain; charset=utf-8", false);
    }
    ("application/octet-stream", false)
}
const MAX_REMOTE_IMAGE_HEADER_BYTES: usize = 16 * 1024;
const MAX_REMOTE_IMAGE_INFORMATIONAL_BLOCKS: usize = 8;
const REMOTE_IMAGE_TIMEOUT_SECS: u64 = 15;
const REMOTE_IMAGE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";
const REMOTE_IMAGE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/bmp",
    "image/x-icon",
    "image/vnd.microsoft.icon",
    "image/svg+xml",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum QaNodeCaller {
    BoundSession {
        session_id: String,
        node_id: String,
        allowed_project_ids: Vec<String>,
        registered_project_ids: Vec<String>,
        allowed_platforms: Vec<String>,
        require_current_lease_owner: bool,
    },
    LocalInstallToken,
}

async fn remove_uncommitted_qa_artifact_file(
    db: &Arc<DeskDb>,
    target: &Path,
    request_id: String,
    platform: String,
    attempt: i64,
    artifact_id: String,
) {
    let meta = run_db(db, move |d| {
        d.get_qa_artifact_meta(&request_id, &platform, attempt, &artifact_id)
    })
    .await;
    if matches!(meta, Ok(None)) {
        let _ = fs::remove_file(target);
    }
}

fn verify_encrypted_remote_hub_session(
    session: &crate::encrypted_remote_ingress::VerifiedRemoteSession,
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let Some(server_state) = ctx.server_state.as_ref() else {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Encrypted remote QA node session cannot be verified.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let live_res = match server_state.encrypted_remote_hub.lock() {
        Ok(hub) => hub.verify_live_http_session(session, method, now_ms),
        Err(_) => Err(crate::encrypted_remote_ingress::RemoteIngressError::SessionClosed),
    };
    if let Err(err) = live_res {
        return Err(Box::new(err.into_response(ctx.skip_csp)));
    }
    Ok(())
}

fn intersect_unique_strings(left: &[String], right: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in left {
        if right.iter().any(|r| r == item) && !out.iter().any(|existing| existing == item) {
            out.push(item.clone());
        }
    }
    out
}

enum ArtifactWriteError {
    Conflict,
    Io,
}

fn parse_env_u64(key: &str, default_value: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(default_value)
}

pub fn check_qa_artifact_quotas(
    payload_bytes: u64,
    job_bytes: u64,
    total_bytes: u64,
    max_artifact_bytes: u64,
    max_job_bytes: u64,
    max_total_bytes: u64,
) -> Result<(), (StatusCode, &'static str, String)> {
    if payload_bytes > max_artifact_bytes {
        return Err((
            StatusCode::INSUFFICIENT_STORAGE,
            "artifact_too_large",
            format!(
                "QA artifact exceeds maximum single-file size ({payload_bytes} > {max_artifact_bytes} bytes)"
            ),
        ));
    }
    if job_bytes.saturating_add(payload_bytes) > max_job_bytes {
        return Err((
            StatusCode::INSUFFICIENT_STORAGE,
            "qa_job_artifact_quota_exceeded",
            format!(
                "QA job artifact quota exceeded ({} > {max_job_bytes} bytes)",
                job_bytes.saturating_add(payload_bytes)
            ),
        ));
    }
    if total_bytes.saturating_add(payload_bytes) > max_total_bytes {
        return Err((
            StatusCode::INSUFFICIENT_STORAGE,
            "qa_artifact_quota_exceeded",
            format!(
                "Total QA artifact storage quota exceeded ({} > {max_total_bytes} bytes)",
                total_bytes.saturating_add(payload_bytes)
            ),
        ));
    }
    Ok(())
}

fn is_safe_qa_path_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg.contains('\0')
        && !lower.contains("%2f")
        && !lower.contains("%5c")
        && !lower.contains("%00")
        && !lower.contains("%2e")
        && !seg.bytes().any(|b| b < 0x20 || b == 0x7f)
}

async fn resolve_qa_node_caller(
    method: &Method,
    ctx: &Batch2Context<'_>,
) -> Result<QaNodeCaller, Box<Response<Full<Bytes>>>> {
    if ctx.attach_session.is_some() || matches!(ctx.ingress_mode, IngressMode::SshAttach { .. }) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Desktop attach sessions cannot access QA node endpoints.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if let IngressMode::EncryptedRemote { session } = ctx.ingress_mode {
        if ctx.bearer_token.is_some()
            || session.role() != af_protocol::RemoteRole::QaNode
            || session.permission_scope() != SCOPE_QA_NODE
        {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Encrypted remote caller does not have qa:node scope.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        verify_encrypted_remote_hub_session(session, method, ctx)?;
        let b1 = ctx.as_batch1();
        let device_id = session.device_id().to_string();
        let binding = match run_db(ctx.db, move |db| {
            db.resolve_active_qa_node_by_node_id(&device_id)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return Err(Box::new(db_error_response(err, &b1))),
        };
        let allowed_project_ids =
            intersect_unique_strings(&binding.project_ids, session.allowed_project_ids());
        return Ok(QaNodeCaller::BoundSession {
            session_id: binding.session_id,
            node_id: binding.node_id,
            allowed_project_ids,
            registered_project_ids: binding.project_ids,
            allowed_platforms: binding.platforms,
            require_current_lease_owner: true,
        });
    }
    if let Some(bearer) = ctx.bearer_token
        && bearer.starts_with("cds_")
    {
        let Some(verified) = ctx.state.verify_cds_token(bearer) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid QA node token",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if verified.scope != SCOPE_QA_NODE {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This endpoint requires a qa:node session scope.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        let Some(node_id) = verified.node_id else {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "qa_node_unauthorized",
                "QA node session is missing bound node identity.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        let b1 = ctx.as_batch1();
        let nid_check = node_id.clone();
        let sid_check = verified.session_id.clone();
        if let Err(err) = run_db(ctx.db, move |db| {
            db.verify_qa_node_session_active(&nid_check, &sid_check)
        })
        .await
        {
            return Err(Box::new(db_error_response(err, &b1)));
        }
        return Ok(QaNodeCaller::BoundSession {
            session_id: verified.session_id,
            node_id,
            registered_project_ids: verified.allowed_project_ids.clone(),
            allowed_project_ids: verified.allowed_project_ids,
            allowed_platforms: verified.allowed_platforms,
            require_current_lease_owner: false,
        });
    }
    if matches!(ctx.ingress_mode, IngressMode::TailscaleServe { .. }) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "QA node endpoints over Tailscale require a qa:node bearer token.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if ctx
        .bearer_token
        .is_some_and(|token| tokens_equal(token, ctx.install_token))
    {
        return Ok(QaNodeCaller::LocalInstallToken);
    }
    Err(Box::new(json_error_opts(
        StatusCode::FORBIDDEN,
        "forbidden",
        "QA node endpoints require a qa:node bearer token or local install bearer token.",
        ctx.csp_host,
        ctx.skip_csp,
    )))
}

fn bind_qa_node_body(
    body: &mut Value,
    caller: &QaNodeCaller,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let QaNodeCaller::BoundSession {
        session_id,
        node_id,
        ..
    } = caller
    else {
        return Ok(());
    };
    let Some(obj) = body.as_object_mut() else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected JSON object body",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    if let Some(raw_node_id) = obj.get("nodeId")
        && !raw_node_id.is_null()
    {
        let matches_bound = raw_node_id
            .as_str()
            .map(str::trim)
            .is_some_and(|supplied| supplied == node_id);
        if !matches_bound {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "qa_node_identity_mismatch",
                "Request nodeId does not match authenticated qa:node session.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }
    if let Some(raw_session_id) = obj.get("sessionId")
        && !raw_session_id.is_null()
    {
        let matches_bound = raw_session_id
            .as_str()
            .map(str::trim)
            .is_some_and(|supplied| supplied == session_id);
        if !matches_bound {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "qa_node_identity_mismatch",
                "Request sessionId does not match authenticated qa:node session.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }
    obj.insert("nodeId".to_string(), json!(node_id));
    obj.insert("sessionId".to_string(), json!(session_id));
    Ok(())
}

fn enforce_bound_qa_node_allowlist(
    body: &mut Value,
    caller: &QaNodeCaller,
    is_claim: bool,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let QaNodeCaller::BoundSession {
        allowed_project_ids,
        registered_project_ids,
        allowed_platforms,
        ..
    } = caller
    else {
        return Ok(());
    };
    if !is_claim && allowed_project_ids.is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "qa_node_scope_mismatch",
            "Authenticated qa:node session has no allowed projects for registration.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    let Some(obj) = body.as_object_mut() else {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected JSON object body",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let mut effective_projects = if is_claim {
        allowed_project_ids.clone()
    } else {
        registered_project_ids.clone()
    };
    if let Some(raw_projs) = obj.get("projectIds")
        && !raw_projs.is_null()
    {
        let Some(arr) = raw_projs.as_array() else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "projectIds must be an array of strings.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        let mut supplied = Vec::new();
        for item in arr {
            let Some(p) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "projectIds must contain non-empty strings.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            };
            if !allowed_project_ids.iter().any(|allowed| allowed == p) {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "qa_node_scope_mismatch",
                    "Requested projectIds exceed authenticated qa:node allowlist.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            if !supplied.iter().any(|existing| existing == p) {
                supplied.push(p.to_string());
            }
        }
        if is_claim && !supplied.is_empty() {
            effective_projects = supplied;
        }
    }
    let mut effective_platforms = allowed_platforms.clone();
    if let Some(raw_plats) = obj.get("platforms")
        && !raw_plats.is_null()
    {
        let Some(arr) = raw_plats.as_array() else {
            return Err(Box::new(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "platforms must be an array of strings.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        let mut supplied = Vec::new();
        for item in arr {
            let Some(p) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return Err(Box::new(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "platforms must contain non-empty strings.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            };
            if !allowed_platforms.iter().any(|allowed| allowed == p) {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "qa_node_scope_mismatch",
                    "Requested platforms exceed authenticated qa:node allowlist.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            if !supplied.iter().any(|existing| existing == p) {
                supplied.push(p.to_string());
            }
        }
        if is_claim && !supplied.is_empty() {
            effective_platforms = supplied;
        }
    }
    obj.insert("projectIds".to_string(), json!(effective_projects));
    obj.insert("platforms".to_string(), json!(effective_platforms));
    if is_claim {
        obj.insert("enforceProjectAllowlist".to_string(), json!(true));
    }
    Ok(())
}

async fn require_bound_session_lease_and_ownership(
    caller: &QaNodeCaller,
    body: &Value,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let QaNodeCaller::BoundSession {
        session_id,
        node_id,
        allowed_project_ids,
        allowed_platforms,
        ..
    } = caller
    else {
        return Ok(());
    };
    let Some(lease_id) = body
        .get("leaseId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "lease_owner_mismatch",
            "Authenticated qa:node job actions require a matching leaseId.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    };
    let b1 = ctx.as_batch1();
    if let (Some(rid), Some(plat), Some(att)) = (request_id, platform, attempt) {
        let rid_s = rid.to_string();
        let plat_s = plat.to_string();
        let nid_s = node_id.clone();
        let sid_s = session_id.clone();
        let projs_s = allowed_project_ids.clone();
        let plats_s = allowed_platforms.clone();
        if let Err(err) = run_db(ctx.db, move |db| {
            db.verify_qa_node_attempt_scope_and_owner(
                &af_desk_db::qa_nodes_leases::QaNodeAttemptAccess {
                    request_id: &rid_s,
                    platform: &plat_s,
                    attempt: att,
                    node_id: &nid_s,
                    session_id: &sid_s,
                    allowed_project_ids: &projs_s,
                    allowed_platforms: &plats_s,
                    require_current_lease_owner: false,
                    expected_lease_id: None,
                },
            )
        })
        .await
        {
            return Err(Box::new(db_error_response(err, &b1)));
        }
    } else {
        let nid_s = node_id.clone();
        let sid_s = session_id.clone();
        let projs_s = allowed_project_ids.clone();
        let plats_s = allowed_platforms.clone();
        if let Err(err) = run_db(ctx.db, move |db| {
            db.verify_qa_node_lease_scope(&lease_id, &nid_s, &sid_s, &projs_s, &plats_s)
        })
        .await
        {
            return Err(Box::new(db_error_response(err, &b1)));
        }
    }
    Ok(())
}

fn write_qa_artifact_atomic_durable(
    target: &Path,
    payload: &[u8],
    expected_sha256: &str,
) -> Result<bool, ArtifactWriteError> {
    let Some(parent) = target.parent() else {
        return Err(ArtifactWriteError::Io);
    };
    fs::create_dir_all(parent).map_err(|_| ArtifactWriteError::Io)?;

    let tmp_path = parent.join(format!(".tmp-{}-{}.part", new_uuid(), std::process::id()));
    let prep_res: Result<(), ()> = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|_| ())?;
        file.write_all(payload).map_err(|_| ())?;
        file.sync_all().map_err(|_| ())?;
        drop(file);
        let verified_bytes = fs::read(&tmp_path).map_err(|_| ())?;
        if verified_bytes.len() != payload.len()
            || !sha256_lower_hex(&verified_bytes).eq_ignore_ascii_case(expected_sha256)
        {
            return Err(());
        }
        Ok(())
    })();

    if prep_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(ArtifactWriteError::Io);
    }

    let link_res = fs::hard_link(&tmp_path, target);
    let _ = fs::remove_file(&tmp_path);

    match link_res {
        Ok(()) => {
            let sync_ok = File::open(parent).and_then(|dir| dir.sync_all()).is_ok();
            if !sync_ok {
                let _ = fs::remove_file(target);
                return Err(ArtifactWriteError::Io);
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = fs::read(target).map_err(|_| ArtifactWriteError::Io)?;
            if existing.len() == payload.len()
                && sha256_lower_hex(&existing).eq_ignore_ascii_case(expected_sha256)
            {
                Ok(false)
            } else {
                Err(ArtifactWriteError::Conflict)
            }
        }
        Err(_) => Err(ArtifactWriteError::Io),
    }
}

pub(crate) struct QaContext<'a> {
    pub manager: &'a Arc<QaBrowserManager>,
    pub db: Option<&'a Arc<DeskDb>>,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

pub(crate) async fn handle_local_qa(
    method: &Method,
    path: &str,
    ctx: QaContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let scope = crate::mobile_project_guard::read_scope(&recall_scope_unverified());
    let allowed = match ctx.db {
        _ if !scope.is_restricted() => None,
        Some(db) => run_db(db, move |db| scope.allowed_in(db))
            .await
            .unwrap_or_else(|_| Some(Vec::new())),
        None => Some(Vec::new()),
    };
    let reply = qa_routes::handle(
        method,
        path,
        ctx.raw_query,
        ctx.manager,
        allowed.as_deref(),
        ctx.body,
    )
    .await?;
    Some(match reply {
        Ok(qa_routes::Reply::Json(status, payload)) => {
            json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Ok(qa_routes::Reply::Png(bytes)) => {
            let response = Response::builder()
                .header(CONTENT_TYPE, "image/png")
                .header(CACHE_CONTROL, "no-store")
                .body(Full::new(Bytes::from(bytes)))
                .expect("static QA image headers are valid");
            with_sandboxed_artifact_headers(response)
        }
        Err(err) => match err.capability {
            Some((capability, reason)) => crate::capability::unavailable_response_with_message(
                capability,
                reason,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            ),
            None => json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            ),
        },
    })
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path.starts_with("/automations") || path.contains("/automations") {
        return handle_automations(method, path, ctx).await;
    }
    if path.starts_with("/prs")
        || path == "/github/connection"
        || path.ends_with("/github")
        || path.contains("/github/")
    {
        return handle_github(method, path, ctx).await;
    }
    if path.starts_with("/qa") {
        return handle_qa(method, path, ctx).await;
    }
    if path == "/usage/breakdown" && *method == Method::POST {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let b1 = ctx.as_batch1();
        let q = parse_query_map(ctx.raw_query);
        let tz_offset = if q.contains_key("tzOffsetMinutes") {
            match crate::routes_batch1::usage::parse_tz_offset_query(&q) {
                Ok(v) => v,
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else if let Some(raw_val) = body.get("tzOffsetMinutes").filter(|v| !v.is_null()) {
            let Some(offset) = raw_val
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .filter(|v| (-840..=840).contains(v))
            else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_tz_offset",
                    "tzOffsetMinutes must be an integer between -840 and 840",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            offset
        } else {
            0
        };
        let group_by = body
            .get("groupBy")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("provider")
            .to_string();
        let (from, to) = crate::routes_batch1::usage::default_usage_date_range(
            body.get("from").and_then(Value::as_str),
            body.get("to").and_then(Value::as_str),
            tz_offset,
        );
        let opt_body = |key: &str| {
            body.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        let params = crate::routes_batch1::usage::UsageBreakdownParams {
            group_by,
            from,
            to,
            host_id: opt_body("hostId"),
            project_id: opt_body("projectId"),
            provider: opt_body("provider"),
            account_id: opt_body("accountId"),
            model: opt_body("model"),
            role: opt_body("role"),
            source: opt_body("source"),
            tz_offset,
        };
        return Some(crate::routes_batch1::usage::handle_usage_breakdown(&b1, params).await);
    }
    if path == "/usage/settings" && *method == Method::PUT {
        let b1 = ctx.as_batch1();
        let mut body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if let Err(msg) = validate_usage_settings_payload(&body) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_usage_settings",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let write_dir = ctx.data_dir.to_path_buf();
        let write_scope = scope.clone();
        let state = std::sync::Arc::clone(ctx.state);
        let written = run_db(ctx.db, move |db| {
            let aliases = if write_scope.is_restricted() {
                Registry::aliases(db)?
            } else {
                Registry::default()
            };
            let _held = crate::budget_store::one_save_at_a_time();
            if write_scope.is_restricted() {
                let mut stored = af_desk_db::settings::read_usage_settings_json(&write_dir);
                if body["budgets"].is_null() {
                    body["budgets"] = stored["budgets"].take();
                } else {
                    crate::mobile_project_scope::keep_hidden_budgets(
                        &aliases,
                        &write_scope,
                        &stored,
                        &mut body,
                    );
                }
            }
            let written = crate::budget_store::save_usage_settings(db, &state, &write_dir, &body);
            Ok((aliases, written))
        })
        .await;
        let (aliases, written) = match written {
            Ok(done) => done,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if let Err(err) = written {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "settings_write_failed",
                &format!("Failed to persist usage settings: {err}"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        crate::budget_alerts::check(ctx.db).await;
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| Ok(db.usage_settings(Some(&data_dir)))).await;
        return Some(match res {
            Ok(mut saved) => {
                crate::mobile_project_scope::filter_settings_value(
                    &aliases,
                    &scope,
                    &mut saved.settings,
                );
                json_response_opts(StatusCode::OK, &saved, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/remote-image" && *method == Method::POST {
        return Some(handle_remote_image_grant(ctx).await);
    }
    if let Some(id) = path.strip_prefix("/remote-image/")
        && *method == Method::GET
    {
        return Some(handle_remote_image_fetch(id, ctx).await);
    }
    None
}

fn validate_usage_settings_payload(body: &Value) -> Result<(), String> {
    let obj = body
        .as_object()
        .ok_or_else(|| "usage settings body must be a JSON object".to_string())?;
    if let Some(tz) = obj.get("timezone").filter(|v| !v.is_null()) {
        let s = tz.as_str().ok_or("timezone must be a string or null")?;
        if s.trim().len() > 128 {
            return Err("timezone exceeds maximum length".to_string());
        }
    }
    if let Some(rw) = obj.get("rateLimitWarnPercent").filter(|v| !v.is_null()) {
        validate_usage_percent(rw, "rateLimitWarnPercent")?;
    }
    if let Some(budgets_val) = obj.get("budgets").filter(|v| !v.is_null()) {
        let budgets = budgets_val.as_array().ok_or("budgets must be an array")?;
        let mut seen = std::collections::HashSet::new();
        for (ix, entry) in budgets.iter().enumerate() {
            validate_usage_budget(entry, &format!("budgets[{ix}]"))?;
            let id = entry["id"].as_str().map(str::trim).unwrap_or_default();
            if !seen.insert(id) {
                return Err(format!("duplicate budget id '{id}'"));
            }
        }
    }
    if let Some(prices_val) = obj.get("prices").filter(|v| !v.is_null()) {
        let prices = prices_val.as_array().ok_or("prices must be an array")?;
        for (ix, entry) in prices.iter().enumerate() {
            validate_usage_price(entry, &format!("prices[{ix}]"))?;
        }
    }
    Ok(())
}

fn public_project_id(aliases: &Registry, value: &mut Value) {
    if let Some(Value::String(id)) = value.get_mut("projectId") {
        aliases.public_id(id);
    }
}

fn public_scoped_record(aliases: &Registry, value: &mut Value) {
    public_project_id(aliases, value);
    if let Some(scope) = value.get_mut("scope") {
        public_project_id(aliases, scope);
    }
}

fn populate_triage_effective_autonomy(
    db: &af_desk_db::DeskDb,
    data_dir: &std::path::Path,
    result: &mut Value,
) {
    let paths = ["/session", "/existing", "/start/session", "/start/existing"];
    let mut ids: Vec<String> = Vec::new();
    let mut targets: Vec<(&'static str, String)> = Vec::new();
    for path in paths {
        if let Some(obj) = result.pointer(path).and_then(Value::as_object)
            && !obj.contains_key("effectiveAutonomy")
            && let Some(sid) = obj
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            if !ids.iter().any(|existing| existing == sid) {
                ids.push(sid.to_string());
            }
            targets.push((path, sid.to_string()));
        }
    }
    if ids.is_empty() {
        return;
    }
    let mut eff_by_id = std::collections::HashMap::new();
    let mut host_login_ids = std::collections::HashSet::new();
    if let Ok(mut sessions) = db.list_sessions_for_permission_cap(&ids) {
        crate::policy_shadow::populate_sessions_effective_autonomy_on_db(
            db,
            data_dir,
            &mut sessions,
        );
        let mut probe_rows =
            Value::Array(sessions.iter().map(|s| json!({ "id": s.id })).collect());
        crate::policy_shadow::enrich_sessions_host_login_in_use_on_db(
            db,
            sessions
                .iter()
                .map(|s| (s.id.as_str(), s.provider.as_str(), s.account_id.as_deref())),
            &mut probe_rows,
        );
        if let Some(rows) = probe_rows.as_array() {
            for (session, row) in sessions.iter().zip(rows.iter()) {
                if row.get("hostLoginInUse").and_then(Value::as_bool) == Some(true) {
                    host_login_ids.insert(session.id.clone());
                }
            }
        }
        for session in sessions {
            if let Some(eff) = session.effective_autonomy {
                eff_by_id.insert(session.id, eff);
            }
        }
    }
    for (path, sid) in targets {
        let eff = eff_by_id.get(&sid).cloned().unwrap_or_else(|| {
            af_protocol::policy::AutonomyLevel::ReadOnly
                .as_str()
                .to_string()
        });
        if let Some(obj) = result.pointer_mut(path).and_then(Value::as_object_mut) {
            obj.insert("effectiveAutonomy".to_string(), Value::String(eff));
            if host_login_ids.contains(&sid) && obj.get("accountId") == Some(&Value::Null) {
                obj.insert("hostLoginInUse".to_string(), Value::Bool(true));
            }
        }
    }
}

fn public_triage_result(aliases: &Registry, mut result: (Value, i64)) -> (Value, i64) {
    for path in [
        "/item",
        "/session",
        "/existing",
        "/start/session",
        "/start/existing",
    ] {
        if let Some(record) = result.0.pointer_mut(path) {
            public_scoped_record(aliases, record);
        }
    }
    result
}

async fn handle_triage_route(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let checks_enabled = ctx
        .server_state
        .as_ref()
        .is_some_and(|srv| crate::completion_checks::is_feature_enabled(&srv.batch3_state.session));
    if path == "/automations/triage/report" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some(mut project_id) = body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "projectId is required",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let Some(issue_number) = body
            .get("issueNumber")
            .or_else(|| body.get("issue").and_then(|i| i.get("number")))
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
        else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "issueNumber is required",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let decision = body
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("ready");
        if decision != "ready" {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "status": "recorded" }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .or_else(|| {
                body.get("issue")
                    .and_then(|i| i.get("title"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("")
            .to_string();
        let data_dir = ctx.data_dir.to_path_buf();
        let report_initiator = af_desk_db::UsageInitiatorKind::for_session_start(
            body.get("startedBy")
                .filter(|v| !v.is_null())
                .unwrap_or(&json!({ "kind": "automation" })),
            Some(crate::policy_shadow::elevation_grant_for_actor(ctx.actor)),
            false,
        );
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            aliases.storage_id(&mut project_id);
            let allow_start = body
                .get("policyAllowStart")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let resolved_body = if allow_start || body.get("provider").is_some() {
                let resolved = af_desk_db::resolve_session_body_with_enabled_provider(
                    db,
                    &data_dir,
                    "task",
                    Some(&project_id),
                    None,
                    &body,
                )?;
                if crate::providers::is_agy_read_only_resolved_session_body(&data_dir, &resolved) {
                    return Err(af_desk_db::DbError::Conflict {
                        code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        message: crate::providers::agy_read_only_unavailable_message(),
                    });
                }
                resolved
            } else {
                body
            };
            let mut result = db.report_triage_ready(
                &project_id,
                issue_number,
                &title,
                &resolved_body,
                report_initiator,
            )?;
            crate::completion_checks::show_approved_commands_on_triage_start(
                db,
                checks_enabled,
                &data_dir,
                &mut result.0,
            );
            populate_triage_effective_autonomy(db, &data_dir, &mut result.0);
            Ok(public_triage_result(&aliases, result))
        })
        .await;
        return Some(match res {
            Ok((mut val, seq)) => {
                if let Some(obj) = val.as_object_mut() {
                    obj.entry("seq").or_insert_with(|| json!(seq));
                }
                json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
            }
            Err(af_desk_db::DbError::Conflict { code, .. })
                if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                crate::providers::agy_read_only_unavailable_response(
                    Some(ctx.data_dir),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }
    if let Some(rest) = path.strip_prefix("/automations/triage/")
        && *method == Method::POST
    {
        if let Some(raw_item_id) = rest.strip_suffix("/accept")
            && !raw_item_id.contains('/')
        {
            let id = match decode_triage_item_id(raw_item_id) {
                Ok(decoded) => decoded,
                Err(msg) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let data_dir = ctx.data_dir.to_path_buf();
            let accept_initiator = af_desk_db::UsageInitiatorKind::for_session_start(
                &json!({ "kind": "user" }),
                Some(crate::policy_shadow::elevation_grant_for_actor(ctx.actor)),
                false,
            );
            let res = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let project_id = db.get_inbox_item(&id)?.project_id;
                let resolved = af_desk_db::resolve_session_body_with_enabled_provider(
                    db,
                    &data_dir,
                    "task",
                    project_id.as_deref(),
                    None,
                    &body,
                )?;
                if crate::providers::is_agy_read_only_resolved_session_body(&data_dir, &resolved) {
                    return Err(af_desk_db::DbError::Conflict {
                        code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
                        message: crate::providers::agy_read_only_unavailable_message(),
                    });
                }
                let mut result = db.accept_triage_inbox_item(&id, &resolved, accept_initiator)?;
                crate::completion_checks::show_approved_commands_on_triage_start(
                    db,
                    checks_enabled,
                    &data_dir,
                    &mut result.0,
                );
                populate_triage_effective_autonomy(db, &data_dir, &mut result.0);
                Ok(public_triage_result(&aliases, result))
            })
            .await;
            return Some(match res {
                Ok((mut val, seq)) => {
                    if let Some(obj) = val.as_object_mut() {
                        obj.entry("seq").or_insert_with(|| json!(seq));
                    }
                    json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                }
                Err(af_desk_db::DbError::Conflict { code, .. })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    crate::providers::agy_read_only_unavailable_response(
                        Some(ctx.data_dir),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(raw_item_id) = rest.strip_suffix("/decline")
            && !raw_item_id.contains('/')
        {
            let id = match decode_triage_item_id(raw_item_id) {
                Ok(decoded) => decoded,
                Err(msg) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                Ok(public_triage_result(
                    &aliases,
                    db.decline_triage_inbox_item(&id, &body)?,
                ))
            })
            .await;
            return Some(match res {
                Ok((mut val, seq)) => {
                    if let Some(obj) = val.as_object_mut() {
                        obj.entry("seq").or_insert_with(|| json!(seq));
                    }
                    json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    None
}

fn decode_triage_item_id(raw: &str) -> Result<String, &'static str> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes())
        .map_err(|_| "Invalid percent-encoding in triage item id")?;
    if decoded.trim().is_empty()
        || decoded.contains('/')
        || decoded.contains('\\')
        || decoded.contains('\0')
        || decoded == "."
        || decoded.contains("..")
    {
        return Err("Invalid triage item id");
    }
    Ok(decoded)
}

fn automation_matches_bot(auto: &af_desk_db::AutomationRecord, bot_id: &str) -> bool {
    let target_match = auto
        .target
        .get("botId")
        .or_else(|| auto.target.get("bot_id"))
        .and_then(Value::as_str)
        .is_some_and(|s| s == bot_id);
    if target_match {
        return true;
    }
    let action_match = auto
        .action
        .get("botId")
        .or_else(|| auto.action.get("bot_id"))
        .and_then(Value::as_str)
        .is_some_and(|s| s == bot_id);
    if action_match {
        return true;
    }
    let bot_prefix = format!("bot:{bot_id}");
    auto.created_by
        .as_deref()
        .is_some_and(|c| c == bot_id || c == bot_prefix)
}

fn automation_for_phone(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    id: &str,
) -> Result<af_desk_db::AutomationRecord, DbError> {
    let mut found = vec![db.get_automation(id)?];
    crate::mobile_project_scope::retain_automations(db, aliases, scope, &mut found)?;
    found.pop().ok_or_else(|| DbError::NotFound {
        code: "automation_not_found",
        message: format!("No automation {id}"),
    })
}

fn storage_filter(aliases: &Registry, mut id: Option<String>) -> Option<String> {
    if let Some(id) = &mut id {
        aliases.storage_id(id);
    }
    id
}

fn map_target(target: &mut Value, map: impl Fn(&mut String)) {
    for field in ["projectId", "project_id"] {
        if let Some(Value::String(id)) = target.get_mut(field) {
            map(id);
        }
    }
}

fn storage_automation_target(aliases: &Registry, payload: &mut Value) {
    if let Some(target) = payload.get_mut("target") {
        map_target(target, |id| {
            let trimmed = id.trim();
            if trimmed.len() != id.len() {
                *id = trimmed.to_owned();
            }
            aliases.storage_id(id);
        });
    }
}

fn public_run(aliases: &Registry, run: &mut AutomationRunRecord) {
    if let Some(id) = &mut run.project_id {
        aliases.public_id(id);
    }
    public_project_id(aliases, &mut run.scope);
}

fn public_automation_item(aliases: &Registry, item: &mut Value) {
    if let Some(target) = item.pointer_mut("/automation/target") {
        public_project_id(aliases, target);
    }
    if let Some(Value::Array(states)) = item.get_mut("states") {
        for state in states {
            public_project_id(aliases, state);
        }
    }
    if let Some(run) = item.get_mut("lastRun") {
        public_scoped_record(aliases, run);
    }
}

fn automation_response(
    db: &DeskDb,
    aliases: &Registry,
    data_dir: Option<&Path>,
    mut auto: AutomationRecord,
    project: Option<&str>,
    scope: &RecallProjectScope,
) -> Result<Value, DbError> {
    if let Some(dir) = data_dir {
        let mut items = crate::automation_engine::build_automation_list_items(
            db,
            Some(dir),
            std::slice::from_ref(&auto),
            project,
            scope,
        )?;
        let mut item = items.pop().unwrap_or_else(|| json!({}));
        public_automation_item(aliases, &mut item);
        Ok(item)
    } else {
        map_target(&mut auto.target, |id| aliases.public_id(id));
        if let Some(ev) = auto.trigger.get("event").and_then(Value::as_str) {
            let canonical =
                crate::automation_engine::canonical_automation_event_name(ev).to_string();
            if canonical != ev
                && let Some(obj) = auto.trigger.as_object_mut()
            {
                obj.insert("event".to_string(), json!(canonical));
            }
        }
        Ok(serde_json::to_value(auto)?)
    }
}

async fn handle_automations(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let format_list = parse_query_map(ctx.raw_query)
        .get("format")
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|s| s == "list");

    if path == "/automations" {
        return match *method {
            Method::GET => {
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let q = parse_query_map(ctx.raw_query);
                let bot_filter = q
                    .get("botId")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let project_filter = q
                    .get("projectId")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let want_list_envelope = project_filter.is_some() || format_list;
                let data_dir = ctx.data_dir.to_path_buf();
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let project_filter = storage_filter(&aliases, project_filter);
                    let mut list = db.list_automations()?;
                    crate::mobile_project_scope::retain_automations(
                        db, &aliases, &scope, &mut list,
                    )?;
                    if let Some(ref bid) = bot_filter {
                        list.retain(|a| automation_matches_bot(a, bid));
                    }
                    if let Some(ref pid) = project_filter {
                        list.retain(|a| {
                            scope.allows(Some(pid), &aliases)
                                && crate::automation_engine::automation_matches_project(a, pid)
                        });
                    }
                    if want_list_envelope {
                        let mut items = crate::automation_engine::build_automation_list_items(
                            db,
                            Some(&data_dir),
                            &list,
                            project_filter.as_deref(),
                            &scope,
                        )?;
                        for item in &mut items {
                            public_automation_item(&aliases, item);
                        }
                        Ok(json!({ "automations": items, "errors": [] }))
                    } else {
                        for auto in &mut list {
                            map_target(&mut auto.target, |id| aliases.public_id(id));
                        }
                        Ok(serde_json::to_value(list)?)
                    }
                })
                .await;
                Some(match res {
                    Ok(payload) => {
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let mut resolved =
                    match crate::automations_catalog::resolve_create_automation_payload(
                        &body,
                        ctx.data_dir,
                    ) {
                        Ok(v) => v,
                        Err((status, code, msg)) => {
                            return Some(json_error_opts(
                                status,
                                code,
                                &msg,
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    };
                if let Some(trig) = resolved.get("trigger")
                    && let Err((code, msg)) =
                        crate::timezone::validate_local_cron_trigger_timezone(trig, None, true)
                {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let create_actor = ctx.actor.to_string();
                let data_dir = ctx.data_dir.to_path_buf();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    storage_automation_target(&aliases, &mut resolved);
                    keep_automation_in_scope(db, &aliases, &scope, &mut resolved)?;
                    let auto = db.create_automation_with_actor(&resolved, &create_actor)?;
                    automation_response(
                        db,
                        &aliases,
                        format_list.then_some(&data_dir),
                        auto,
                        None,
                        &scope,
                    )
                })
                .await;
                Some(match res {
                    Ok(payload) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(
                            StatusCode::CREATED,
                            &payload,
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    if path == "/automations/import" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if crate::automation_engine::is_sharing_source_payload(&body) {
            let source = body.get("source").cloned().unwrap_or_else(|| body.clone());
            let pid = body
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let select = match body.get("select").filter(|v| !v.is_null()) {
                Some(Value::Array(arr)) if arr.len() <= 50 => Some(
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect::<Vec<_>>(),
                ),
                Some(_) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "select must be an array of at most 50 file names",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                None => None,
            };
            let import_actor = ctx.actor.to_string();
            let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
            let res = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let pid = match storage_filter(&aliases, pid) {
                    None if scope.is_restricted() => {
                        Some(default_project_in_scope(db, &aliases, &scope)?)
                    }
                    pid => pid,
                };
                let (mut created, failed) = crate::automation_engine::import_sharing_source(
                    db,
                    &source,
                    pid.as_deref(),
                    select.as_deref(),
                    &import_actor,
                )?;
                for item in &mut created {
                    public_automation_item(&aliases, item);
                }
                Ok((created, failed))
            })
            .await;
            return Some(match res {
                Ok((created, failed)) => {
                    if !created.is_empty()
                        && let Some(ref server_state) = ctx.server_state
                    {
                        crate::event_hub::sync_db_events_and_notify(
                            ctx.db,
                            &server_state.batch4_state,
                        )
                        .await;
                    }
                    let status = if created.is_empty() {
                        StatusCode::OK
                    } else {
                        StatusCode::CREATED
                    };
                    json_response_opts(
                        status,
                        &json!({ "created": created, "failed": failed }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        let items = match crate::automation_engine::extract_import_items(&body) {
            Ok(v) => v,
            Err(msg) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let import_actor = ctx.actor.to_string();
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let mut items = items;
            for item in &mut items {
                storage_automation_target(&aliases, item);
                keep_automation_in_scope(db, &aliases, &scope, item)?;
            }
            let mut imported = db.import_automations_with_actor(&items, &import_actor)?;
            for auto in &mut imported {
                map_target(&mut auto.target, |id| aliases.public_id(id));
            }
            Ok(imported)
        })
        .await;
        return Some(match res {
            Ok(imported) => {
                if let Some(ref server_state) = ctx.server_state {
                    crate::event_hub::sync_db_events_and_notify(ctx.db, &server_state.batch4_state)
                        .await;
                }
                json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "ok": true,
                        "count": imported.len(),
                        "imported": imported,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/automations/import/preview" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if crate::automation_engine::is_sharing_source_payload(&body) {
            let source = body.get("source").unwrap_or(&body);
            return Some(
                match crate::automation_engine::preview_sharing_source(source) {
                    Ok(items) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "items": items }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(msg) => json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                },
            );
        }
        let items = match crate::automation_engine::extract_import_items(&body) {
            Ok(v) => v,
            Err(msg) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "count": items.len(),
                "items": items,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/automations/import/link" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let raw_url = body
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if raw_url.is_empty()
            || raw_url.len() > MAX_REMOTE_IMAGE_URL_LEN
            || !raw_url.starts_with("https://")
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Automation import link must be an https:// URL of at most 2048 characters",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if let Err(msg) = validate_ssrf_remote_image_url(raw_url) {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "ssrf_blocked",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let (fetch_url, is_gist_api) =
            match crate::automation_engine::rewrite_automation_link_url(raw_url) {
                Ok(v) => v,
                Err(msg) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
        let (content_type, payload) =
            match fetch_remote_automation_link(&fetch_url, is_gist_api, ctx).await {
                Ok(v) => v,
                Err(failure) => {
                    return Some(json_error_opts(
                        failure.status,
                        failure.code,
                        &failure.message,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
        return Some(
            match crate::automation_engine::parse_downloaded_link_payload(
                &fetch_url,
                is_gist_api,
                &content_type,
                &payload,
            ) {
                Ok((source, items)) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "source": source, "items": items }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(msg) => json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            },
        );
    }
    if path == "/automations/reload" && *method == Method::POST {
        let data_dir = ctx.data_dir.to_path_buf();
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let mut list = db.list_automations()?;
            crate::mobile_project_scope::retain_automations(db, &aliases, &scope, &mut list)?;
            let (count, mut items) = crate::automation_engine::build_automation_list_response(
                db,
                Some(&data_dir),
                &list,
                &scope,
            )?;
            for item in &mut items {
                public_automation_item(&aliases, item);
            }
            Ok((count, items))
        })
        .await;
        return Some(match res {
            Ok((active_count, automations)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "activeCount": active_count,
                    "automations": automations,
                    "errors": [],
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/automations/events" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let event_type = body
            .get("event")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        if event_type.is_empty() {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Event name is required",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let pid = body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let payload = body.get("payload").cloned().unwrap_or_else(|| json!({}));
        let dispatched = if let Some(server_state) = &ctx.server_state {
            let aliases = match run_db(ctx.db, Registry::aliases).await {
                Ok(aliases) => aliases,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let pid = storage_filter(&aliases, pid.map(str::to_owned));
            let runtime = crate::automation_engine::AutomationRuntime {
                db: Arc::clone(ctx.db),
                state: Arc::clone(&server_state.batch3_state.session),
                realtime: Arc::clone(&server_state.batch4_state),
                data_dir: ctx.data_dir.to_path_buf(),
            };
            let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
            let (mut runs, _) = crate::automation_engine::dispatch_automation_event_with_outcome(
                &runtime,
                event_type,
                pid.as_deref(),
                &payload,
                &scope,
            )
            .await;
            for run in &mut runs {
                public_run(&aliases, run);
            }
            runs
        } else {
            Vec::new()
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "count": dispatched.len(),
                "runs": dispatched,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/automations/export" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let project_filter = parse_query_map(ctx.raw_query).remove("projectId");
        let token = ctx.install_token.to_owned();
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let mut list = db.list_automations()?;
            crate::mobile_project_scope::retain_automations(db, &aliases, &scope, &mut list)?;
            if let Some(pid) = storage_filter(&aliases, project_filter) {
                if pid.trim().is_empty() {
                    return Err(crate::automation_engine::bad_db(
                        "invalid_request",
                        "Invalid projectId",
                    ));
                }
                list.retain(|a| {
                    scope.allows(Some(&pid), &aliases)
                        && crate::automation_engine::automation_matches_project(a, &pid)
                });
            }
            crate::automation_engine::sharing::export_all(&list, &token)
        })
        .await;
        return Some(match res {
            Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/automations/templates" && matches!(*method, Method::GET | Method::HEAD) {
        let items = crate::automations_catalog::list_templates(ctx.data_dir);
        return Some(json_response_opts(
            StatusCode::OK,
            &items,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/automations/upcoming" && matches!(*method, Method::GET | Method::HEAD) {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let project_id = q
            .get("projectId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let limit = q
            .get("limit")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(20);
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let project_id = storage_filter(&aliases, project_id);
            let mut upcoming = crate::automations_catalog::list_upcoming_runs(
                db,
                &data_dir,
                project_id.as_deref(),
                &aliases,
                &scope,
                limit,
            )?;
            if let Value::Array(items) = &mut upcoming {
                for item in items {
                    public_project_id(&aliases, item);
                }
            }
            Ok(upcoming)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/automations/power-gate" && matches!(*method, Method::GET | Method::HEAD) {
        let snapshot = if let Some(ref server_state) = ctx.server_state {
            server_state.power_gate.refresh().await;
            server_state.power_gate.power().snapshot()
        } else if let Some(pg) = ctx.state.power_gate() {
            pg.refresh().await;
            pg.power().snapshot()
        } else {
            crate::power_gate::BackgroundRunPower::fail_closed().snapshot()
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &snapshot,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/automations/runs" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(100);
        let project_filter = q
            .get("projectId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let automation_filter = q
            .get("automationId")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let status_filter = q
            .get("status")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let project_filter = storage_filter(&aliases, project_filter);
            let mut runs = db.list_scheduled_runs_filtered(
                project_filter.as_deref(),
                automation_filter.as_deref(),
                status_filter.as_deref(),
                scope.allowed_ids(None, &aliases).as_deref(),
                limit,
            )?;
            Ok(runs
                .iter_mut()
                .map(|run| {
                    public_run(&aliases, run);
                    crate::automation_engine::run_to_contract(run)
                })
                .collect::<Vec<_>>())
        })
        .await;
        return Some(match res {
            Ok(runs) => json_response_opts(StatusCode::OK, &runs, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/automations/precheck/validate-args" && *method == Method::POST {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if let Err(err) = af_desk_db::validate_schedule_payload_dates(&body) {
            return Some(db_error_response(err, &b1));
        }
        if let Some(trig) = body.get("trigger")
            && let Err(err) = af_desk_db::validate_schedule_payload_dates(trig)
        {
            return Some(db_error_response(err, &b1));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path.starts_with("/automations/triage") {
        return handle_triage_route(method, path, ctx).await;
    }
    if let Some(rest) = path.strip_prefix("/automations/runs/") {
        if let Some(rid) = rest.strip_suffix("/cancel")
            && *method == Method::POST
        {
            let rt = ctx.server_state.as_ref().map(|server_state| {
                crate::automation_engine::AutomationRuntime {
                    db: Arc::clone(ctx.db),
                    state: Arc::clone(&server_state.batch3_state.session),
                    realtime: Arc::clone(&server_state.batch4_state),
                    data_dir: ctx.data_dir.to_path_buf(),
                }
            });
            let aliases = match run_db(ctx.db, Registry::aliases).await {
                Ok(aliases) => aliases,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let res =
                crate::automation_engine::cancel_automation_run_with_turn(rt.as_ref(), ctx.db, rid)
                    .await
                    .map(|mut run| {
                        public_run(&aliases, &mut run);
                        run
                    });
            return Some(match res {
                Ok(run) => json_response_opts(
                    StatusCode::OK,
                    &crate::automation_engine::run_to_contract(&run),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !rest.contains('/') && *method == Method::GET {
            let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
            let run_id = rest.to_string();
            let res = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let mut run = db.get_automation_run(&run_id)?;
                if !crate::mobile_project_scope::automation_run_in_scope(
                    db, &aliases, &scope, &run_id,
                )? {
                    return Err(DbError::NotFound {
                        code: "automation_run_not_found",
                        message: format!("No automation run {run_id}"),
                    });
                }
                public_run(&aliases, &mut run);
                Ok(run)
            })
            .await;
            return Some(match res {
                Ok(run) => json_response_opts(
                    StatusCode::OK,
                    &crate::automation_engine::run_to_contract(&run),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = path.strip_prefix("/projects/")
        && let Some((pid, sub)) = rest.split_once("/automations/")
    {
        if pid.is_empty() || pid.contains('/') {
            return None;
        }
        let mut project_id = match decode_path_id(pid, "Project id", false, ctx) {
            Ok(v) => v,
            Err(resp) => return Some(*resp),
        };
        match (method, sub) {
            (&Method::GET | &Method::PATCH, "settings") => {
                let enabled = if *method == Method::PATCH {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    Some(body.get("enabled").and_then(Value::as_bool).unwrap_or(true))
                } else {
                    None
                };
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    aliases.storage_id(&mut project_id);
                    let mut settings = match enabled {
                        Some(enabled) => {
                            db.set_project_automation_settings(&project_id, enabled)?
                        }
                        None => db.get_project_automation_settings(&project_id)?,
                    };
                    public_project_id(&aliases, &mut settings);
                    Ok(settings)
                })
                .await;
                return Some(match res {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, "starter") => {
                let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let enable = body.get("enable").and_then(Value::as_bool).unwrap_or(false);
                let data_dir = ctx.data_dir.to_path_buf();
                let starter_actor = ctx.actor.to_string();
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    aliases.storage_id(&mut project_id);
                    let mut result = crate::automations_catalog::create_starter_set(
                        db,
                        &data_dir,
                        &project_id,
                        enable,
                        &starter_actor,
                    )?;
                    if let Some(Value::Array(autos)) = result.get_mut("automations") {
                        for auto in autos {
                            if let Some(target) = auto.get_mut("target") {
                                public_project_id(&aliases, target);
                            }
                        }
                    }
                    Ok(result)
                })
                .await;
                return Some(match res {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            _ => {}
        }
    }

    if let Some(rest) = path.strip_prefix("/automations/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        let sub = parts.next();
        match (method, sub) {
            (&Method::GET, None) => {
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let data_dir = ctx.data_dir.to_path_buf();
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let auto = automation_for_phone(db, &aliases, &scope, &id)?;
                    automation_response(
                        db,
                        &aliases,
                        format_list.then_some(&data_dir),
                        auto,
                        None,
                        &scope,
                    )
                })
                .await;
                return Some(match res {
                    Ok(payload) => {
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::PATCH, None) => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                if let Some(trig) = body.get("trigger")
                    && let Err(msg) = crate::automation_engine::validate_trigger_spec(trig)
                {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if let Some(guards) = body.get("guards")
                    && let Err(msg) = crate::automation_engine::validate_guards_spec(guards)
                {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let patch_actor = ctx.actor.to_string();
                let is_owner = crate::oncall_repro::is_owner_approval_actor(ctx.actor);
                let data_dir = ctx.data_dir.to_path_buf();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let mut body = body;
                    if let Some(trig) = body.get("trigger") {
                        let existing_auto = db.get_automation(&id)?;
                        if let Err((code, msg)) =
                            crate::timezone::validate_local_cron_trigger_timezone(
                                trig,
                                Some(&existing_auto.trigger),
                                false,
                            )
                        {
                            return Err(af_desk_db::DbError::InvalidInput { code, message: msg });
                        }
                    }
                    storage_automation_target(&aliases, &mut body);
                    if body.get("target").is_some() {
                        keep_automation_in_scope(db, &aliases, &scope, &mut body)?;
                    }
                    let auto =
                        db.update_automation_with_actor(&id, &body, &patch_actor, is_owner)?;
                    automation_response(
                        db,
                        &aliases,
                        format_list.then_some(&data_dir),
                        auto,
                        None,
                        &scope,
                    )
                })
                .await;
                return Some(match res {
                    Ok(payload) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::DELETE, None) => {
                let res = run_db(ctx.db, move |db| db.delete_automation(&id)).await;
                return Some(match res {
                    Ok(()) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, Some("enable" | "disable")) => {
                let enabled = sub == Some("enable");
                let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let project_id = body
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let data_dir = ctx.data_dir.to_path_buf();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let project_id = storage_filter(&aliases, project_id);
                    let current = db.get_automation(&id)?;
                    let is_all_projects =
                        crate::automation_engine::target_project_id(&current.target).is_none();
                    let auto = if let Some(ref pid) = project_id
                        && is_all_projects
                    {
                        db.set_automation_enabled_override(&id, pid, enabled)?;
                        current
                    } else {
                        db.update_automation(&id, &json!({ "enabled": enabled }))?
                    };
                    automation_response(
                        db,
                        &aliases,
                        format_list.then_some(&data_dir),
                        auto,
                        project_id.as_deref(),
                        &scope,
                    )
                })
                .await;
                return Some(match res {
                    Ok(payload) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, Some("run")) => {
                let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let aliases = match run_db(ctx.db, Registry::aliases).await {
                    Ok(aliases) => aliases,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let pid = storage_filter(
                    &aliases,
                    body.get("projectId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .map(ToString::to_string),
                );
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let run_id = id.clone();
                let pid = match run_db(ctx.db, move |db| {
                    crate::automation_engine::automation_run_project(db, &scope, &run_id, pid)
                })
                .await
                {
                    Ok(pid) => pid,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
                let conflict = body.get("conflict").filter(|v| !v.is_null()).cloned();
                let context = body.get("context").filter(|v| !v.is_null()).cloned();
                if let Some(ref server_state) = ctx.server_state {
                    let runtime = crate::automation_engine::AutomationRuntime {
                        db: Arc::clone(ctx.db),
                        state: Arc::clone(&server_state.batch3_state.session),
                        realtime: Arc::clone(&server_state.batch4_state),
                        data_dir: ctx.data_dir.to_path_buf(),
                    };
                    use crate::automation_engine::{AutomationExecuteError, ManualRunOutcome};
                    return Some(
                        match crate::automation_engine::execute_manual_automation_run(
                            &runtime,
                            &id,
                            pid.as_deref(),
                            conflict.as_ref(),
                            force,
                            context.as_ref(),
                            ctx.actor,
                        )
                        .await
                        {
                            Ok(outcome) => {
                                let mut out_body = match outcome {
                                    ManualRunOutcome::Started(run) => {
                                        json!({ "status": "started", "run": crate::automation_engine::run_to_contract(&run), "sessionId": run.session_id })
                                    }
                                    ManualRunOutcome::Skipped(run) => {
                                        json!({ "status": "skipped", "run": crate::automation_engine::run_to_contract(&run) })
                                    }
                                    ManualRunOutcome::Queued {
                                        run,
                                        session_id,
                                        behind,
                                    } => {
                                        json!({ "status": "queued", "run": crate::automation_engine::run_to_contract(&run), "sessionId": session_id, "behind": behind })
                                    }
                                    ManualRunOutcome::Joined { session_id } => {
                                        json!({ "status": "joined", "sessionId": session_id })
                                    }
                                };
                                if let Some(run) = out_body.get_mut("run") {
                                    public_scoped_record(&aliases, run);
                                }
                                json_response_opts(
                                    StatusCode::OK,
                                    &out_body,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            }
                            Err(AutomationExecuteError::Conflict(mut existing)) => {
                                for run in &mut existing {
                                    public_scoped_record(&aliases, run);
                                }
                                json_response_opts(
                                    StatusCode::CONFLICT,
                                    &json!({
                                        "error": {
                                            "code": "automation_run_conflict",
                                            "message": "Automation already has an active run",
                                            "existing": existing,
                                        },
                                        "status": "conflict",
                                        "existing": existing,
                                    }),
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            }
                            Err(AutomationExecuteError::PolicyDenied(reason)) => {
                                crate::policy_shadow::stop_deny_http_response(
                                    reason,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            }
                            Err(AutomationExecuteError::ProviderUpdateInProgress) => {
                                crate::provider_update::provider_update_in_progress_response(
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            }
                            Err(AutomationExecuteError::Db(err)) => db_error_response(err, &b1),
                        },
                    );
                }
                let host_mode_fb = ctx.host_state.current_mode();
                let data_dir_fb = ctx.data_dir.to_path_buf();
                let id_fb = id;
                let pid_fb = pid;
                let stop_fb = run_db(ctx.db, move |db| {
                    let auto = db.get_automation(&id_fb)?;
                    let settings = af_desk_db::read_settings_json(&data_dir_fb);
                    let global_paused =
                        crate::policy_shadow::read_automations_globally_paused(&settings);
                    let eff_pid = crate::automation_engine::resolve_effective_project_id(
                        db,
                        &auto,
                        pid_fb.as_deref(),
                    );
                    let project_paused = match eff_pid.as_deref() {
                        Some(p) => db.is_automation_project_paused(&auto.id, p)?,
                        None => false,
                    };
                    if let Err(reason) = crate::policy_shadow::enforce_stop_policy(
                        db,
                        host_mode_fb,
                        global_paused,
                        project_paused,
                    ) {
                        return Err(crate::policy_shadow::stop_deny_db_error(reason));
                    }
                    let mut run = db.create_automation_run(&id_fb, pid_fb.as_deref())?;
                    public_run(&aliases, &mut run);
                    Ok(run)
                })
                .await;
                return Some(match stop_fb {
                    Ok(run) => json_response_opts(StatusCode::OK, &run, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (
                &Method::POST,
                Some("pause" | "resume" | "skip-next" | "unskip-next" | "clear-override"),
            ) => {
                let paused = if sub == Some("pause") {
                    Some(true)
                } else if sub == Some("resume") {
                    Some(false)
                } else {
                    None
                };
                let skip = if sub == Some("skip-next") {
                    Some(true)
                } else if sub == Some("unskip-next") {
                    Some(false)
                } else {
                    None
                };
                let clear = sub == Some("clear-override");
                let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let pid = body
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "_global")
                    .map(str::to_owned);
                let data_dir = ctx.data_dir.to_path_buf();
                let action_kind = sub.unwrap_or_default().to_string();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let pid = storage_filter(&aliases, pid);
                    let scope_pid = pid.as_deref();
                    let auto = db.get_automation(&id)?;
                    db.set_automation_schedule_flag(
                        &id,
                        scope_pid.unwrap_or("_global"),
                        paused,
                        skip,
                        clear,
                    )?;
                    if action_kind == "skip-next" || action_kind == "unskip-next" {
                        let upcoming = crate::automations_catalog::list_upcoming_runs(
                            db, &data_dir, scope_pid, &aliases, &scope, 100,
                        )?;
                        let want_skipped = action_kind == "skip-next";
                        let mut matched = upcoming
                            .as_array()
                            .and_then(|arr| {
                                arr.iter().find(|item| {
                                    item.get("automationId").and_then(Value::as_str)
                                        == Some(id.as_str())
                                        && scope_pid.is_none_or(|sp| {
                                            item.get("projectId").and_then(Value::as_str)
                                                == Some(sp)
                                        })
                                        && item.get("skipped").and_then(Value::as_bool)
                                            == Some(want_skipped)
                                })
                            })
                            .cloned()
                            .unwrap_or(Value::Null);
                        public_project_id(&aliases, &mut matched);
                        if want_skipped {
                            Ok(json!({ "ok": true, "skipped": matched }))
                        } else {
                            Ok(json!({ "ok": true, "next": matched }))
                        }
                    } else {
                        let mut out = automation_response(
                            db,
                            &aliases,
                            Some(&data_dir),
                            auto,
                            scope_pid,
                            &scope,
                        )?;
                        if let Some(obj) = out.as_object_mut() {
                            obj.insert("ok".to_string(), json!(true));
                        }
                        Ok(out)
                    }
                })
                .await;
                return Some(match res {
                    Ok(payload) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::GET, Some("export")) => {
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let token = ctx.install_token.to_owned();
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let auto = automation_for_phone(db, &aliases, &scope, &id)?;
                    crate::automation_engine::sharing::export_one(&auto, &token)
                })
                .await;
                return Some(match res {
                    Ok(a) => json_response_opts(StatusCode::OK, &a, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, Some("duplicate")) => {
                let dup_actor = ctx.actor.to_string();
                let data_dir = ctx.data_dir.to_path_buf();
                let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    let orig = db.get_automation(&id)?;
                    let mut trig = orig.trigger.clone();
                    if let Some(obj) = trig.as_object_mut() {
                        obj.remove("timezoneRuleChangedAtMs");
                        if obj
                            .get("type")
                            .and_then(Value::as_str)
                            .is_some_and(|t| t.eq_ignore_ascii_case("cron"))
                            && obj.get("timezoneRule").is_none_or(Value::is_null)
                        {
                            obj.insert(
                                "timezoneRule".to_string(),
                                json!(af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LEGACY),
                            );
                        }
                    }
                    if let Err((code, msg)) =
                        crate::timezone::validate_local_cron_trigger_timezone(&trig, None, false)
                    {
                        return Err(af_desk_db::DbError::InvalidInput { code, message: msg });
                    }
                    let mut copy = json!({
                        "name": format!("{} (copy)", orig.name),
                        "description": orig.description,
                        "enabled": false,
                        "trigger": trig,
                        "action": orig.action,
                        "target": orig.target,
                        "guards": orig.guards,
                    });
                    keep_automation_in_scope(db, &aliases, &scope, &mut copy)?;
                    let auto = db.create_automation_with_actor(&copy, &dup_actor)?;
                    automation_response(
                        db,
                        &aliases,
                        format_list.then_some(&data_dir),
                        auto,
                        None,
                        &scope,
                    )
                })
                .await;
                return Some(match res {
                    Ok(payload) => {
                        if let Some(ref server_state) = ctx.server_state {
                            crate::event_hub::sync_db_events_and_notify(
                                ctx.db,
                                &server_state.batch4_state,
                            )
                            .await;
                        }
                        json_response_opts(
                            StatusCode::CREATED,
                            &payload,
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            _ => {}
        }
    }

    None
}

fn gh_json(status: StatusCode, val: &Value, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_response_opts(status, val, ctx.csp_host, ctx.skip_csp)
}
fn gh_err(
    s: StatusCode,
    code: &'static str,
    msg: &str,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(s, code, msg, ctx.csp_host, ctx.skip_csp)
}
fn gh_bad_req(msg: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    gh_err(StatusCode::BAD_REQUEST, "invalid_request", msg, ctx)
}
fn repo_or_err(
    p: &af_desk_db::ProjectRecord,
    ctx: &Batch2Context<'_>,
) -> Result<crate::factory::ports::RepoRef, Box<Response<Full<Bytes>>>> {
    crate::factory::loop_task::resolve_project_repo(p).ok_or_else(|| {
        Box::new(gh_err(
            StatusCode::CONFLICT,
            "github_repo_not_configured",
            "Project has no GitHub repository configured",
            ctx,
        ))
    })
}
async fn load_project_repo(
    ctx: &Batch2Context<'_>,
    pid: &str,
) -> Result<crate::factory::ports::RepoRef, Box<Response<Full<Bytes>>>> {
    let p_id = pid.to_string();
    let project = run_db(ctx.db, move |db| db.get_project(&p_id))
        .await
        .map_err(|e| Box::new(db_error_response(e, &ctx.as_batch1())))?;
    repo_or_err(&project, ctx)
}
fn github_port_error_response(
    err: crate::factory::ports::PortError,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    use crate::factory::ports::PortError;
    if matches!(err, PortError::GhUnauthenticated(..)) {
        ctx.state.github_connection.forget_login();
    }
    let (st, code, msg) = match err {
        PortError::GhNotFound => (
            StatusCode::SERVICE_UNAVAILABLE,
            "gh_not_found",
            "GitHub CLI (gh) is not installed".into(),
        ),
        PortError::GhUnauthenticated(_, m) => (StatusCode::UNAUTHORIZED, "gh_unauthenticated", m),
        PortError::NotFound(m) => (StatusCode::NOT_FOUND, "github_not_found", m),
        PortError::Conflict(m) => (StatusCode::CONFLICT, "github_merge_conflict", m),
        PortError::InvalidInput(m) => (StatusCode::BAD_REQUEST, "invalid_request", m),
        other => (
            StatusCode::BAD_GATEWAY,
            "github_cli_failed",
            other.to_string(),
        ),
    };
    gh_err(st, code, &msg, ctx)
}
enum MergeHeadShaError {
    Missing,
    Invalid(String),
}

fn parse_merge_head_sha(body: &Value) -> Result<String, MergeHeadShaError> {
    let opt = |k: &str| match body.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                return Ok(None);
            }
            if t.starts_with('-')
                || t.bytes()
                    .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            {
                return Err(MergeHeadShaError::Invalid(format!(
                    "{k} must be a valid commit SHA"
                )));
            }
            Ok(Some(t.to_string()))
        }
        Some(_) => Err(MergeHeadShaError::Invalid(format!("{k} must be a string"))),
    };
    match (opt("sha")?, opt("headSha")?) {
        (Some(a), Some(b)) if !a.eq_ignore_ascii_case(&b) => Err(MergeHeadShaError::Invalid(
            "sha and headSha must match when both are provided".into(),
        )),
        (Some(a), _) | (None, Some(a)) => Ok(a),
        (None, None) => Err(MergeHeadShaError::Missing),
    }
}
fn filter_github_list(items: &mut Vec<Value>, raw_query: Option<&str>, is_pr: bool) {
    let q = parse_query_map(raw_query);
    if let Some(st) = q.get("state").map(|s| s.trim().to_ascii_lowercase())
        && matches!(st.as_str(), "open" | "closed")
    {
        let open = st == "open";
        items.retain(|v| {
            let s = v.get("state").and_then(Value::as_str).unwrap_or("");
            if open {
                s == "open" || (is_pr && s == "draft")
            } else {
                s == "closed" || (is_pr && s == "merged")
            }
        });
    }
    if let Some(limit) = q.get("limit").and_then(|v| v.parse::<usize>().ok()) {
        items.truncate(limit.clamp(1, 500));
    }
}
async fn fail_sync(
    ctx: &Batch2Context<'_>,
    project_id: &str,
    err: crate::factory::ports::PortError,
) -> Response<Full<Bytes>> {
    let (pid, msg) = (project_id.to_string(), err.to_string());
    let _ = run_db(ctx.db, move |db| db.record_github_sync_error(&pid, &msg)).await;
    github_port_error_response(err, ctx)
}
fn public_github_record(aliases: &Registry, record: &mut Value) {
    public_project_id(aliases, record);
    if let Some((stored, suffix)) = record
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| id.split_once(':'))
        && let Some(public) = record.get("projectId").and_then(Value::as_str)
        && stored != public
    {
        record["id"] = Value::String(format!("{public}:{suffix}"));
    }
}

async fn find_pr_and_project(
    ctx: &Batch2Context<'_>,
    aliases: &Registry,
    scope: &RecallProjectScope,
    mut pr_ref: String,
    project_id: Option<String>,
) -> Result<(Value, Option<af_desk_db::ProjectRecord>), Box<Response<Full<Bytes>>>> {
    let project_id = storage_filter(aliases, project_id);
    if let Some((prefix, _)) = pr_ref.split_once(':') {
        let mut pid = prefix.trim().to_owned();
        aliases.storage_id(&mut pid);
        if pid != prefix {
            pr_ref.replace_range(..prefix.len(), &pid);
        }
    }
    let scope_db = scope.clone();
    let (mut pr, project) = run_db(ctx.db, move |db| {
        if !scope_db.is_restricted() {
            let pr = db.find_github_pr(&pr_ref, project_id.as_deref())?;
            let project = pr
                .get("projectId")
                .and_then(Value::as_str)
                .map(|pid| db.get_project(pid))
                .transpose()?;
            return Ok((pr, project));
        }
        let db_aliases = Registry::aliases(db)?;
        let pr = db.find_github_pr_scoped(&pr_ref, project_id.as_deref(), |row_pid, eff_pid| {
            let visible = scope_db.allows(Some(row_pid), &db_aliases);
            let matches_filter = eff_pid
                .is_none_or(|pid| RecallProjectScope::same_project_id(pid, row_pid, &db_aliases));
            visible && matches_filter
        })?;
        let project = pr
            .get("projectId")
            .and_then(Value::as_str)
            .map(|pid| {
                let mut stored = pid.to_string();
                db_aliases.storage_id(&mut stored);
                db.get_project(&stored)
            })
            .transpose()?;
        Ok((pr, project))
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))?;
    public_github_record(aliases, &mut pr);
    Ok((pr, project))
}
async fn list_project_github(
    ctx: &Batch2Context<'_>,
    gh: &crate::factory::github_gh::GhCli,
    aliases: &Registry,
    pid: String,
    is_pr: bool,
) -> Response<Full<Bytes>> {
    let (conn, res) = tokio::join!(
        ctx.state.github_connection.recent(gh),
        run_db(ctx.db, move |db| Ok((
            if is_pr {
                db.list_github_prs(&pid)?
            } else {
                db.list_github_issues(&pid)?
            },
            db.get_github_sync_status(&pid)?
        ))),
    );
    match res {
        Ok((mut list, mut sync)) => {
            filter_github_list(&mut list, ctx.raw_query, is_pr);
            for record in &mut list {
                public_github_record(aliases, record);
            }
            if let Some(sync) = &mut sync {
                public_project_id(aliases, sync);
            }
            gh_json(
                StatusCode::OK,
                &json!({ "connection": conn, "sync": sync, (if is_pr { "prs" } else { "issues" }): list }),
                ctx,
            )
        }
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

fn decode_path_id(
    raw: &str,
    label: &str,
    allow_slash: bool,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes()).map_err(|_| {
        Box::new(gh_bad_req(
            &format!("Invalid percent-encoding in {label}"),
            ctx,
        ))
    })?;
    let trimmed = if allow_slash {
        decoded.trim().trim_matches('/')
    } else {
        decoded.trim()
    };
    if trimmed.is_empty()
        || (!allow_slash && trimmed.contains('/'))
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err(Box::new(gh_bad_req(&format!("{label} is invalid"), ctx)));
    }
    Ok(trimmed.to_string())
}

async fn handle_github(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    use crate::factory::ports::{GithubPort, PortError, PrState};
    let b1 = ctx.as_batch1();
    let gh = crate::factory::github_gh::GhCli::new();
    let is_get = *method == Method::GET || *method == Method::HEAD;
    if path == "/github/connection" && is_get {
        let status = ctx.state.github_connection.recheck(&gh).await;
        return Some(gh_json(StatusCode::OK, &status, ctx));
    }

    if let Some(rest) = path.strip_prefix("/sessions/")
        && let Some(sid) = rest.strip_suffix("/github")
        && !sid.contains('/')
        && is_get
    {
        let session_id = match decode_path_id(sid, "Session id", false, ctx) {
            Ok(v) => v,
            Err(resp) => return Some(*resp),
        };
        let (conn, res) = tokio::join!(
            ctx.state.github_connection.recent(&gh),
            run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                let mut links = db.list_session_github(&session_id)?;
                if let Some(pr) = links.get_mut("pr") {
                    public_github_record(&aliases, pr);
                }
                Ok(links)
            })
        );
        return Some(match res {
            Ok(links) => gh_json(
                StatusCode::OK,
                &json!({
                    "connection": conn,
                    "issue": links.get("issue").cloned().unwrap_or(Value::Null),
                    "pr": links.get("pr").cloned().unwrap_or(Value::Null),
                }),
                ctx,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(pr_rest) = path.strip_prefix("/prs/") {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let aliases = match run_db(ctx.db, Registry::aliases).await {
            Ok(aliases) => aliases,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if let Some(pr_id) = pr_rest.strip_suffix("/merge")
            && *method == Method::POST
        {
            let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let merge_method = body
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("squash")
                .trim()
                .to_ascii_lowercase();
            if !matches!(merge_method.as_str(), "squash" | "merge" | "rebase") {
                return Some(gh_bad_req(
                    "merge method must be squash, merge, or rebase",
                    ctx,
                ));
            }
            let expected_sha = match parse_merge_head_sha(&body) {
                Ok(v) => Some(v),
                Err(MergeHeadShaError::Missing) => None,
                Err(MergeHeadShaError::Invalid(msg)) => return Some(gh_bad_req(&msg, ctx)),
            };
            let project_id_opt = body
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let pr_ref = match decode_path_id(pr_id, "Pull request identifier", true, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            if let Some(requested) = project_id_opt.as_deref()
                && let Some(refusal) =
                    crate::features::af_cli::access::refuse_phone_outside_project(
                        requested,
                        &ctx.as_af(),
                    )
                    .await
            {
                return Some(refusal);
            }
            let (pr, project_opt) =
                match find_pr_and_project(ctx, &aliases, &scope, pr_ref, project_id_opt).await {
                    Ok(pair) => pair,
                    Err(resp)
                        if scope.is_restricted() && resp.status() == StatusCode::NOT_FOUND =>
                    {
                        return Some(*crate::features::af_cli::access::project_forbidden(
                            &ctx.as_af(),
                        ));
                    }
                    Err(resp) => return Some(*resp),
                };
            let Some(project) = project_opt else {
                return Some(gh_err(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Project not found",
                    ctx,
                ));
            };
            if let Some(refusal) = crate::features::af_cli::access::refuse_phone_outside_project(
                &project.id,
                &ctx.as_af(),
            )
            .await
            {
                return Some(refusal);
            }
            let repo = match repo_or_err(&project, ctx) {
                Ok(r) => r,
                Err(resp) => return Some(*resp),
            };
            let Some(number) = pr.get("number").and_then(Value::as_u64).filter(|&n| n > 0) else {
                return Some(gh_err(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Pull request number not found",
                    ctx,
                ));
            };
            let Some(sha) = expected_sha else {
                return Some(gh_err(
                    StatusCode::BAD_REQUEST,
                    "missing_head_sha",
                    "sha or headSha is required to merge a pull request",
                    ctx,
                ));
            };
            match gh.pr_status(&repo, number).await {
                Ok(live) if live.state != PrState::Open => {
                    return Some(gh_err(
                        StatusCode::CONFLICT,
                        "github_merge_conflict",
                        "Pull request is not open",
                        ctx,
                    ));
                }
                Ok(live) if !live.head_sha.eq_ignore_ascii_case(&sha) => {
                    return Some(gh_err(
                        StatusCode::CONFLICT,
                        "head_sha_mismatch",
                        &format!(
                            "Pull request head SHA '{}' does not match expected '{sha}'",
                            live.head_sha
                        ),
                        ctx,
                    ));
                }
                Err(
                    err @ (PortError::NotFound(_)
                    | PortError::GhNotFound
                    | PortError::GhUnauthenticated(..)),
                ) => {
                    return Some(github_port_error_response(err, ctx));
                }
                _ => {}
            }
            let merge_sha = match gh.merge_pr(&repo, number, &merge_method, Some(&sha)).await {
                Ok(sha_opt) => sha_opt,
                Err(err) => return Some(github_port_error_response(err, ctx)),
            };
            let pid_mark = project.id;
            let number_i64 = i64::try_from(number).unwrap_or(i64::MAX);
            return Some(
                match run_db(ctx.db, move |db| {
                    db.mark_github_pr_merged(&pid_mark, number_i64)
                })
                .await
                {
                    Ok(mut pr_val) => {
                        if let Some(srv) = ctx.server_state.as_ref() {
                            crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state)
                                .await;
                        }
                        public_github_record(&aliases, &mut pr_val);
                        gh_json(
                            StatusCode::OK,
                            &json!({ "ok": true, "merged": true, "sha": merge_sha, "pr": pr_val }),
                            ctx,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                },
            );
        }
        if let Some(pr_id) = pr_rest.strip_suffix("/diff")
            && is_get
        {
            let scope = match &b1.recall_scope {
                Ok(scope) => scope,
                Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
            };
            let pr_ref = match decode_path_id(pr_id, "Pull request identifier", true, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            let project_id = parse_query_map(ctx.raw_query)
                .get("projectId")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let (pr, project_opt) =
                match find_pr_and_project(ctx, &aliases, scope, pr_ref, project_id).await {
                    Ok(pair) => pair,
                    Err(resp) => return Some(*resp),
                };
            let Some(project) = project_opt else {
                return Some(gh_err(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Project not found",
                    ctx,
                ));
            };
            if !scope.allows(Some(&project.id), &aliases) {
                return Some(gh_err(
                    StatusCode::NOT_FOUND,
                    "pr_not_found",
                    "Pull request not found",
                    ctx,
                ));
            }
            let repo = match repo_or_err(&project, ctx) {
                Ok(r) => r,
                Err(resp) => return Some(*resp),
            };
            let Some(number) = pr.get("number").and_then(Value::as_u64).filter(|&n| n > 0) else {
                return Some(gh_err(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "Pull request number not found",
                    ctx,
                ));
            };
            return Some(match gh.view_pr_diff(&repo, number).await {
                Ok(diff) => gh_json(StatusCode::OK, &diff, ctx),
                Err(PortError::GhUnauthenticated(_, message)) => {
                    ctx.state.github_connection.forget_login();
                    gh_err(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "gh_unauthenticated",
                        &message,
                        ctx,
                    )
                }
                Err(err) => github_port_error_response(err, ctx),
            });
        }
        if is_get {
            let pr_ref = match decode_path_id(pr_rest, "Pull request identifier", true, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            let project_id = parse_query_map(ctx.raw_query)
                .get("projectId")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let (mut pr, project_opt) =
                match find_pr_and_project(ctx, &aliases, &scope, pr_ref, project_id).await {
                    Ok(pair) => pair,
                    Err(resp) => return Some(*resp),
                };
            let number = pr["number"].as_u64().unwrap_or(0);
            if number > 0
                && let Some(repo) = project_opt
                    .as_ref()
                    .and_then(crate::factory::loop_task::resolve_project_repo)
                && let Ok(mut live) = gh.view_pr_details(&repo, number).await
                && let (Some(live_obj), Some(cached_obj)) = (live.as_object_mut(), pr.as_object())
            {
                for key in ["id", "projectId", "sessionId", "linkedIssues"] {
                    if let Some(val) = cached_obj.get(key) {
                        live_obj.insert(key.into(), val.clone());
                    }
                }
                pr = live;
            }
            if let Some(obj) = pr.as_object_mut() {
                for (k, def) in [
                    ("body", json!("")),
                    ("additions", json!(0)),
                    ("deletions", json!(0)),
                    ("changedFiles", json!(0)),
                    ("files", json!([])),
                    ("linkedIssues", json!([])),
                ] {
                    obj.entry(k).or_insert(def);
                }
            }
            return Some(gh_json(StatusCode::OK, &pr, ctx));
        }
    }

    if let Some(rest) = path.strip_prefix("/projects/")
        && let Some((pid, sub)) = rest.split_once("/github")
    {
        if pid.contains('/') {
            return Some(gh_bad_req("Project id is invalid", ctx));
        }
        let raw_project_id = match decode_path_id(pid, "Project id", false, ctx) {
            Ok(v) => v,
            Err(resp) => return Some(*resp),
        };
        let aliases = match run_db(ctx.db, Registry::aliases).await {
            Ok(aliases) => aliases,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let mut project_id = raw_project_id.clone();
        aliases.storage_id(&mut project_id);
        let is_github_sub = matches!(
            (method, sub),
            (&Method::POST, "/sync")
                | (&Method::GET | &Method::POST, "/issues")
                | (&Method::GET, "/prs")
        ) || (is_get
            && sub
                .strip_prefix("/issues/")
                .is_some_and(|n| !n.contains('/')));
        if is_github_sub
            && let Some(refusal) = crate::features::af_cli::access::refuse_phone_outside_project(
                &project_id,
                &ctx.as_af(),
            )
            .await
        {
            if refusal.status() == StatusCode::FORBIDDEN {
                let not_found =
                    crate::mobile_project_guard::BoundResource::Project(raw_project_id).not_found();
                return Some(gh_err(
                    not_found.status,
                    not_found.code,
                    &not_found.message,
                    ctx,
                ));
            }
            return Some(refusal);
        }
        if sub == "/sync" && *method == Method::POST {
            let repo = match load_project_repo(ctx, &project_id).await {
                Ok(r) => r,
                Err(resp) => return Some(*resp),
            };
            let mut issues = match gh.sync_project_issues(&repo).await {
                Ok(list) => list,
                Err(err) => return Some(fail_sync(ctx, &project_id, err).await),
            };
            let pid_prev = project_id.clone();
            let prev_comment_counts = run_db(ctx.db, move |db| {
                db.github_synced_issue_comment_counts(&pid_prev)
            })
            .await
            .unwrap_or_default();
            if !prev_comment_counts.is_empty() {
                let mut fetched = 0usize;
                for issue in &mut issues {
                    let Some(num) = issue.get("number").and_then(Value::as_i64) else {
                        continue;
                    };
                    let new_count = issue.get("comments").and_then(Value::as_i64).unwrap_or(0);
                    let Some(&prev_count) = prev_comment_counts.get(&num) else {
                        continue;
                    };
                    if new_count > prev_count {
                        if fetched >= 20 {
                            if let Some(obj) = issue.as_object_mut() {
                                obj.insert("commentsUnverified".into(), json!(true));
                            }
                            continue;
                        }
                        fetched += 1;
                        match gh.view_issue_details(&repo, num as u64).await {
                            Ok((detail, all_comments)) => {
                                apply_issue_detail_comments(
                                    issue,
                                    prev_count,
                                    &detail,
                                    &all_comments,
                                );
                            }
                            Err(_) => {
                                if let Some(obj) = issue.as_object_mut() {
                                    obj.insert("commentsUnverified".into(), json!(true));
                                }
                            }
                        }
                    }
                }
            }
            let mut prs = match gh.sync_project_prs(&repo).await {
                Ok(list) => list,
                Err(err) => return Some(fail_sync(ctx, &project_id, err).await),
            };
            if let Err(err) = crate::session_pr_feedback::discover_verified_project_pr_owners(
                ctx.db,
                &project_id,
                &repo,
                &mut prs,
            )
            .await
            {
                return Some(db_error_response(err, &b1));
            }
            let fresh_prs = prs.clone();
            let pid_save = project_id.clone();
            let (res, synced_committed) = run_db(ctx.db, move |db| {
                let (saved_issues, saved_prs) = db.sync_github_cache(&pid_save, &issues, &prs)?;
                let bind_res = crate::session_pr_feedback::bind_verified_synced_project_prs(
                    db, &pid_save, &fresh_prs,
                );
                let sync_status = db.get_github_sync_status(&pid_save);
                Ok(match (bind_res, sync_status) {
                    (Ok(_), Ok(status)) => (Ok((saved_issues, saved_prs, status)), true),
                    (Err(err), _) | (_, Err(err)) => (Err(err), true),
                })
            })
            .await
            .unwrap_or_else(|err| (Err(err), false));
            if synced_committed && let Some(srv) = ctx.server_state.as_ref() {
                crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state).await;
            }
            return Some(match res {
                Ok((mut saved_issues, mut saved_prs, sync_status)) => {
                    for record in saved_issues.iter_mut().chain(&mut saved_prs) {
                        public_github_record(&aliases, record);
                    }
                    let mut payload = json!({
                        "ok": true, "projectId": project_id, "lastSyncAt": Value::Null,
                        "lastError": Value::Null, "intervalMs": 60_000, "nextSyncAt": Value::Null,
                        "repo": repo.slug(), "syncedIssues": saved_issues.len(), "syncedPrs": saved_prs.len(),
                        "issues": saved_issues, "prs": saved_prs,
                    });
                    if let (Some(dst), Some(Value::Object(src))) =
                        (payload.as_object_mut(), sync_status)
                    {
                        for (k, v) in src {
                            dst.insert(k, v);
                        }
                    }
                    public_project_id(&aliases, &mut payload);
                    gh_json(StatusCode::OK, &payload, ctx)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if sub == "/issues" {
            return match *method {
                Method::GET => {
                    Some(list_project_github(ctx, &gh, &aliases, project_id, false).await)
                }
                Method::POST => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let Some(title) = body
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                    else {
                        return Some(gh_bad_req("Issue title is required", ctx));
                    };
                    let issue_body = body
                        .get("body")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    let labels: Vec<String> = body
                        .get("labels")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|v| {
                            v.as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                        })
                        .collect();
                    let repo = match load_project_repo(ctx, &project_id).await {
                        Ok(r) => r,
                        Err(resp) => return Some(*resp),
                    };
                    let created = match gh
                        .create_issue(&repo, &title, issue_body.as_deref(), &labels)
                        .await
                    {
                        Ok(val) => val,
                        Err(err) => return Some(github_port_error_response(err, ctx)),
                    };
                    Some(
                        match run_db(ctx.db, move |db| {
                            db.record_created_github_issue(&project_id, &created)
                        })
                        .await
                        {
                            Ok(mut issue) => {
                                if let Some(srv) = ctx.server_state.as_ref() {
                                    crate::event_hub::sync_db_events_and_notify(
                                        ctx.db,
                                        &srv.batch4_state,
                                    )
                                    .await;
                                }
                                public_project_id(&aliases, &mut issue);
                                gh_json(StatusCode::CREATED, &issue, ctx)
                            }
                            Err(err) => db_error_response(err, &b1),
                        },
                    )
                }
                _ => None,
            };
        }
        if let Some(num_raw) = sub.strip_prefix("/issues/")
            && !num_raw.contains('/')
            && is_get
        {
            let Some(number) = num_raw.parse::<i64>().ok().filter(|&n| n > 0) else {
                return Some(gh_bad_req("Issue number must be a positive integer", ctx));
            };
            if let Ok(repo) = load_project_repo(ctx, &project_id).await
                && let Ok((live_issue, comments)) =
                    gh.view_issue_details(&repo, number as u64).await
            {
                let pid_up = project_id.clone();
                if let Ok(mut saved) = run_db(ctx.db, move |db| {
                    db.upsert_github_issue(&pid_up, &live_issue)
                })
                .await
                {
                    public_project_id(&aliases, &mut saved);
                    if let Some(obj) = saved.as_object_mut() {
                        obj.insert("recentComments".into(), Value::Array(comments));
                    }
                    return Some(gh_json(StatusCode::OK, &saved, ctx));
                }
            }
            return Some(
                match run_db(ctx.db, move |db| db.get_github_issue(&project_id, number)).await {
                    Ok(mut issue) => {
                        public_project_id(&aliases, &mut issue);
                        if let Some(obj) = issue.as_object_mut() {
                            obj.insert("recentComments".into(), json!([]));
                        }
                        gh_json(StatusCode::OK, &issue, ctx)
                    }
                    Err(err) => db_error_response(err, &b1),
                },
            );
        }
        if sub == "/prs" && *method == Method::GET {
            return Some(list_project_github(ctx, &gh, &aliases, project_id, true).await);
        }
    }
    None
}

fn sanitize_qa_approver_label(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(128)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn resolve_qa_approver(
    ctx: &Batch2Context<'_>,
) -> Result<(String, &'static str), Box<Response<Full<Bytes>>>> {
    if ctx.actor.starts_with("desktop_owner:") {
        return Ok(("local-human".to_string(), "desktop_owner"));
    }
    if ctx.actor.starts_with("ssh_attach:") {
        let Some(attach) = ctx.attach_session else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing verified desktop attach session for QA approval",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        return Ok((
            sanitize_qa_approver_label(&attach.label, "Nara Desktop"),
            "ssh_attach",
        ));
    }
    if crate::tool_approvals::is_mobile_standard_actor(ctx.actor) {
        let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing mobile session bearer token for QA approval",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        let Some(verified) = ctx.state.verify_cds_token(bearer) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Mobile session token is invalid or expired",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if verified.scope != SCOPE_MOBILE_STANDARD {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Only mobile:standard sessions can approve QA requests",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        return Ok((
            sanitize_qa_approver_label(&verified.label, "Mobile Device"),
            "mobile_standard",
        ));
    }
    Err(Box::new(json_error_opts(
        StatusCode::FORBIDDEN,
        "forbidden",
        "Only desktop owner or mobile:standard sessions can approve QA requests",
        ctx.csp_host,
        ctx.skip_csp,
    )))
}

fn parse_qa_attempt_segment(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<i64, Box<Response<Full<Bytes>>>> {
    raw.parse::<i64>().ok().filter(|&n| n >= 1).ok_or_else(|| {
        Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Attempt must be a positive integer",
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })
}

const QA_COMMIT_SHA_GIT_TIMEOUT: Duration = Duration::from_secs(5);
const QA_GIT_KILL_GRACE: Duration = Duration::from_millis(200);
const MAX_QA_GIT_OUTPUT_BYTES: u64 = 64 * 1024;
const QA_GIT_STERILE_ARGS: [&str; 6] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.excludesFile=/dev/null",
];

enum QaRequestCommitPlan {
    Done(CreateQaRequestOutcome),
    NeedsGitHead(String),
}

#[derive(Debug, PartialEq, Eq)]
enum QaCommitShaError {
    Unavailable(String),
    Timeout,
    SpawnFailed,
}

impl QaCommitShaError {
    fn into_response(self, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
        match self {
            Self::Unavailable(message) => json_error_opts(
                StatusCode::CONFLICT,
                "commit_sha_unavailable",
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Self::Timeout => json_error_opts(
                StatusCode::GATEWAY_TIMEOUT,
                "commit_sha_timeout",
                "Timed out resolving git HEAD commit SHA for project",
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Self::SpawnFailed => json_error_opts(
                StatusCode::BAD_GATEWAY,
                "commit_sha_resolution_failed",
                "Failed to execute git to resolve project HEAD",
                ctx.csp_host,
                ctx.skip_csp,
            ),
        }
    }
}

fn prepare_qa_request_body(
    body: &mut Value,
) -> Result<(String, Option<String>, bool), (&'static str, String)> {
    let Some(obj) = body.as_object_mut() else {
        return Err(("invalid_request", "Expected JSON object body".to_string()));
    };
    let project_id = obj
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ("invalid_request", "projectId is required".to_string()))?
        .to_string();
    let af_run = match obj.get("afRun") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => {
            return Err(("invalid_request", "afRun must be a string".to_string()));
        }
    };
    if af_run
        .as_deref()
        .is_some_and(|run| run.starts_with(af_desk_db::qa_oncall_repro::ONCALL_REPRO_AF_RUN_PREFIX))
    {
        return Err((
            "invalid_request",
            "afRun must be an af run id, not an on-call repro key".to_string(),
        ));
    }
    let needs_server_sha = match obj.get("commitSha") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) if s.trim().is_empty() => {
            obj.remove("commitSha");
            true
        }
        Some(Value::String(s)) if is_valid_qa_commit_sha(s.trim()) => false,
        Some(_) => {
            return Err((
                "invalid_request",
                "commitSha must be a 7-64 char non-zero hex git commit SHA".to_string(),
            ));
        }
    };
    Ok((project_id, af_run, needs_server_sha))
}

async fn read_bounded_stream<R: tokio::io::AsyncRead + Unpin>(
    stream: Option<R>,
    limit: u64,
) -> (Vec<u8>, bool) {
    let Some(reader) = stream else {
        return (Vec::new(), false);
    };
    let mut buf = Vec::new();
    let mut limited = reader.take(limit.saturating_add(1));
    let _ = limited.read_to_end(&mut buf).await;
    if buf.len() as u64 > limit {
        buf.truncate(limit as usize);
        (buf, true)
    } else {
        (buf, false)
    }
}

struct QaGitProcessGuard {
    child: Option<tokio::process::Child>,
    pgid: u32,
    stdout_task: Option<tokio::task::JoinHandle<(Vec<u8>, bool)>>,
    stderr_task: Option<tokio::task::JoinHandle<(Vec<u8>, bool)>>,
}

impl QaGitProcessGuard {
    fn disarm(&mut self) {
        self.child = None;
        self.stdout_task = None;
        self.stderr_task = None;
    }

    async fn reap(&mut self) {
        if let Some(child) = self.child.as_mut() {
            crate::providers::drivers::reap_held_process_group(child, self.pgid, QA_GIT_KILL_GRACE)
                .await;
            self.child = None;
        }
        if let Some(task) = self.stdout_task.take() {
            task.abort();
        }
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

impl Drop for QaGitProcessGuard {
    fn drop(&mut self) {
        if let Some(task) = self.stdout_task.take() {
            task.abort();
        }
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            #[cfg(unix)]
            if crate::providers::drivers::is_safe_child_pgid(self.pgid) {
                let _ = crate::providers::drivers::signal_process_group(self.pgid, "KILL");
            }
        }
    }
}

async fn run_qa_git_command(
    program: &std::ffi::OsStr,
    workdir: &Path,
    args: &[&str],
    deadline: tokio::time::Instant,
) -> Result<std::process::Output, QaCommitShaError> {
    if deadline
        .checked_duration_since(tokio::time::Instant::now())
        .is_none_or(|d| d.is_zero())
    {
        return Err(QaCommitShaError::Timeout);
    }
    let mut cmd = crate::git_env::command_tokio_without_git_env(program);
    crate::isolated_git::configure_isolated_git_cmd(&mut cmd, workdir);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env_remove(crate::config::TOKEN_ENV_VAR)
        .args(QA_GIT_STERILE_ARGS)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd.spawn().map_err(|err| {
        eprintln!("qa commitSha git spawn failed: {err}");
        QaCommitShaError::SpawnFailed
    })?;
    let pgid = child.id().unwrap_or(0);
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_task =
        tokio::spawn(
            async move { read_bounded_stream(stdout_pipe, MAX_QA_GIT_OUTPUT_BYTES).await },
        );
    let stderr_task =
        tokio::spawn(
            async move { read_bounded_stream(stderr_pipe, MAX_QA_GIT_OUTPUT_BYTES).await },
        );
    let mut guard = QaGitProcessGuard {
        child: Some(child),
        pgid,
        stdout_task: Some(stdout_task),
        stderr_task: Some(stderr_task),
    };

    let wait_and_read = async {
        let Some(child_ref) = guard.child.as_mut() else {
            return Err(std::io::Error::other("qa git child missing"));
        };
        let status = child_ref.wait().await?;
        let (Some(stdout_handle), Some(stderr_handle)) =
            (guard.stdout_task.as_mut(), guard.stderr_task.as_mut())
        else {
            return Err(std::io::Error::other("qa git pipe task missing"));
        };
        let (stdout_res, stderr_res) = tokio::join!(stdout_handle, stderr_handle);
        guard.stdout_task = None;
        guard.stderr_task = None;
        Ok((
            status,
            stdout_res.unwrap_or((Vec::new(), false)),
            stderr_res.unwrap_or((Vec::new(), false)),
        ))
    };

    match tokio::time::timeout_at(deadline, wait_and_read).await {
        Ok(Ok((status, (stdout, stdout_exceeded), (stderr, _)))) => {
            guard.disarm();
            if stdout_exceeded {
                return Err(QaCommitShaError::Unavailable(
                    "Failed to resolve git HEAD commit SHA for project".to_string(),
                ));
            }
            Ok(std::process::Output {
                status,
                stdout,
                stderr,
            })
        }
        Ok(Err(err)) => {
            guard.reap().await;
            eprintln!("qa commitSha git wait failed: {err}");
            Err(QaCommitShaError::SpawnFailed)
        }
        Err(_) => {
            guard.reap().await;
            Err(QaCommitShaError::Timeout)
        }
    }
}

fn classify_qa_git_error(
    context: &str,
    status: std::process::ExitStatus,
    stderr: &[u8],
) -> QaCommitShaError {
    let stderr_text = String::from_utf8_lossy(stderr);
    let trimmed = stderr_text.trim();
    if !trimmed.is_empty() {
        eprintln!(
            "qa commitSha git {context} failed (status {:?}): {trimmed}",
            status.code()
        );
    }
    let lower = stderr_text.to_ascii_lowercase();
    let message = if lower.contains("not a git repository") {
        "Project path is not a git repository; cannot resolve commitSha"
    } else if lower.contains("needed a single revision")
        || lower.contains("unknown revision")
        || lower.contains("ambiguous argument")
    {
        "Project git repository has no commits; cannot resolve commitSha"
    } else {
        "Failed to resolve git HEAD commit SHA for project"
    };
    QaCommitShaError::Unavailable(message.to_string())
}

async fn resolve_qa_git_head_sha(repo_path: &str) -> Result<String, QaCommitShaError> {
    resolve_qa_git_head_sha_with_timeout(repo_path, QA_COMMIT_SHA_GIT_TIMEOUT).await
}

async fn resolve_qa_git_head_sha_with_timeout(
    repo_path: &str,
    timeout: Duration,
) -> Result<String, QaCommitShaError> {
    resolve_qa_git_head_sha_with_program(std::ffi::OsStr::new("git"), repo_path, timeout).await
}

async fn resolve_qa_git_head_sha_with_program(
    program: &std::ffi::OsStr,
    repo_path: &str,
    timeout: Duration,
) -> Result<String, QaCommitShaError> {
    let trimmed = repo_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(QaCommitShaError::Unavailable(
            "Project path is empty or invalid; cannot resolve commitSha".to_string(),
        ));
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err(QaCommitShaError::Unavailable(
            "Project path must be an absolute server directory; cannot resolve commitSha"
                .to_string(),
        ));
    }
    let canonical = tokio::fs::canonicalize(path).await.map_err(|_| {
        QaCommitShaError::Unavailable(
            "Project directory does not exist on server; cannot resolve commitSha".to_string(),
        )
    })?;
    let meta = tokio::fs::metadata(&canonical).await.map_err(|_| {
        QaCommitShaError::Unavailable(
            "Project directory does not exist on server; cannot resolve commitSha".to_string(),
        )
    })?;
    if !meta.is_dir() {
        return Err(QaCommitShaError::Unavailable(
            "Project path is not a directory on server; cannot resolve commitSha".to_string(),
        ));
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let toplevel_out = run_qa_git_command(
        program,
        &canonical,
        &["rev-parse", "--show-toplevel"],
        deadline,
    )
    .await?;
    if !toplevel_out.status.success() {
        return Err(classify_qa_git_error(
            "rev-parse --show-toplevel",
            toplevel_out.status,
            &toplevel_out.stderr,
        ));
    }
    let toplevel_raw = String::from_utf8_lossy(&toplevel_out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string();
    let canon_toplevel = tokio::fs::canonicalize(Path::new(&toplevel_raw))
        .await
        .map_err(|_| {
            QaCommitShaError::Unavailable(
                "Project path is not a git repository root; cannot resolve commitSha".to_string(),
            )
        })?;
    if canon_toplevel != canonical {
        return Err(QaCommitShaError::Unavailable(
            "Project path is not a git repository root; cannot resolve commitSha".to_string(),
        ));
    }
    let output = run_qa_git_command(
        program,
        &canonical,
        &["rev-parse", "--verify", "--end-of-options", "HEAD^{commit}"],
        deadline,
    )
    .await?;
    if !output.status.success() {
        return Err(classify_qa_git_error(
            "rev-parse HEAD",
            output.status,
            &output.stderr,
        ));
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !is_valid_qa_commit_sha(&sha) {
        return Err(QaCommitShaError::Unavailable(
            "Resolved git HEAD is not a valid non-zero commit SHA".to_string(),
        ));
    }
    Ok(sha.to_ascii_lowercase())
}

async fn handle_qa(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if path == "/qa/nodes" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let res = run_db(ctx.db, move |db| {
            let mut val = db.list_qa_nodes()?;
            if scope.is_restricted() {
                let aliases = Registry::aliases(db)?;
                let mut any_online = false;
                if let Some(nodes) = val.get_mut("nodes").and_then(Value::as_array_mut) {
                    nodes.retain_mut(|node| {
                        let Some(ids) = node.get_mut("projectIds").and_then(Value::as_array_mut)
                        else {
                            return scope.allows_projectless();
                        };
                        if ids.is_empty() {
                            return scope.allows_projectless();
                        }
                        ids.retain(|id| scope.allows(id.as_str(), &aliases));
                        !ids.is_empty()
                    });
                    any_online = nodes
                        .iter()
                        .any(|node| node.get("online").and_then(Value::as_bool) == Some(true));
                }
                val["anyOnline"] = json!(any_online);
            }
            Ok(val)
        })
        .await;
        return Some(match res {
            Ok(val) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/qa/requests" {
        let scope = match &b1.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        return match *method {
            Method::GET => {
                let query = parse_query_map(ctx.raw_query);
                let project_id = query.get("projectId").filter(|s| !s.is_empty()).cloned();
                let af_run = query.get("afRun").filter(|s| !s.is_empty()).cloned();
                let res = run_db(ctx.db, move |db| {
                    let aliases = Registry::aliases(db)?;
                    db.list_qa_requests_matching(|item| {
                        let row_pid = item.get("projectId").and_then(Value::as_str);
                        row_pid.is_some()
                            && scope.allows_requested(project_id.as_deref(), row_pid, &aliases)
                            && af_run.as_deref().is_none_or(|run| {
                                item.get("afRun").and_then(Value::as_str) == Some(run)
                            })
                    })
                })
                .await;
                Some(match res {
                    Ok(list) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "requests": list }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                let mut body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let (project_id, af_run, needs_server_sha) =
                    match prepare_qa_request_body(&mut body) {
                        Ok(parsed) => parsed,
                        Err((code, message)) => {
                            return Some(json_error_opts(
                                StatusCode::BAD_REQUEST,
                                code,
                                &message,
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    };
                let data_dir = ctx.data_dir.to_path_buf();
                let scope_first = scope.clone();
                let project_id_first = project_id.clone();
                let af_run_first = af_run.clone();
                let body_first = body.clone();
                let data_dir_first = data_dir.clone();
                let plan = run_db(ctx.db, move |db| {
                    let project_visible = scope_first.project_filter(db)?;
                    if !project_visible(project_id_first.trim()) {
                        return Err(DbError::Forbidden {
                            code: "forbidden",
                            message: "Project access denied for QA request".to_string(),
                        });
                    }
                    if !needs_server_sha {
                        return Ok(QaRequestCommitPlan::Done(
                            db.create_or_group_qa_request_with_projection(
                                &body_first,
                                &data_dir_first,
                            )?,
                        ));
                    }
                    let project = match db.get_project(&project_id_first) {
                        Ok(proj) => Some(proj),
                        Err(DbError::NotFound { .. }) => None,
                        Err(err) => return Err(err),
                    };
                    let project_path = project.as_ref().map(|proj| proj.path.as_str());
                    match ProjectionReader::for_data_dir(&data_dir_first).lookup_pr_commit_sha(
                        &project_id_first,
                        project_path,
                        af_run_first.as_deref(),
                    )? {
                        ProjectionPrShaLookup::Found(proj_sha) => {
                            let mut resolved = body_first;
                            if let Some(obj) = resolved.as_object_mut() {
                                obj.insert("commitSha".to_string(), Value::String(proj_sha));
                            }
                            Ok(QaRequestCommitPlan::Done(
                                db.create_or_group_qa_request(&resolved)?,
                            ))
                        }
                        ProjectionPrShaLookup::NoPrForRun => {
                            let run_label = af_run_first.as_deref().unwrap_or("");
                            Err(DbError::Conflict {
                                code: "pr_required",
                                message: format!(
                                    "No pull request commit SHA found in af projection for run '{run_label}'"
                                ),
                            })
                        }
                        ProjectionPrShaLookup::ProjectionUnavailable => {
                            let Some(proj) = project else {
                                return Err(DbError::NotFound {
                                    code: "project_not_found",
                                    message: format!(
                                        "Project not found; cannot resolve commitSha for '{project_id_first}'"
                                    ),
                                });
                            };
                            if proj.archived_at.is_some() {
                                return Err(DbError::Conflict {
                                    code: "project_archived",
                                    message: "Project is archived; cannot resolve commitSha"
                                        .to_string(),
                                });
                            }
                            Ok(QaRequestCommitPlan::NeedsGitHead(proj.path))
                        }
                    }
                })
                .await;
                let res = match plan {
                    Ok(QaRequestCommitPlan::Done(outcome)) => Ok(outcome),
                    Ok(QaRequestCommitPlan::NeedsGitHead(project_path)) => {
                        let resolved_sha = match resolve_qa_git_head_sha(&project_path).await {
                            Ok(sha) => sha,
                            Err(err) => return Some(err.into_response(ctx)),
                        };
                        run_db(ctx.db, move |db| {
                            let project_visible = scope.project_filter(db)?;
                            if !project_visible(project_id.trim()) {
                                return Err(DbError::Forbidden {
                                    code: "forbidden",
                                    message: "Project access denied for QA request".to_string(),
                                });
                            }
                            db.create_or_group_qa_request_with_projection_after_git(
                                &body,
                                &data_dir,
                                &project_path,
                                &resolved_sha,
                            )
                        })
                        .await
                    }
                    Err(err) => Err(err),
                };
                Some(match res {
                    Ok(CreateQaRequestOutcome::Created(req)) => {
                        json_response_opts(StatusCode::CREATED, &req, ctx.csp_host, ctx.skip_csp)
                    }
                    Ok(CreateQaRequestOutcome::Grouped(req)) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "request": req, "grouped": true }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Ok(CreateQaRequestOutcome::SpecMismatch { existing, message }) => {
                        json_response_opts(
                            StatusCode::CONFLICT,
                            &json!({
                                "error": {
                                    "code": "qa_request_spec_mismatch",
                                    "message": message,
                                    "existing": existing,
                                },
                                "existing": existing,
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    if let Some(rest) = path.strip_prefix("/qa/requests/") {
        let scope = match &b1.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        if matches!(scope, RecallProjectScope::Projects(_)) {
            let req_id = rest.split('/').next().unwrap_or_default().to_string();
            let res = run_db(ctx.db, move |db| {
                let project_visible = scope.project_filter(db)?;
                let request = db.get_qa_request(&req_id)?;
                if request["projectId"].as_str().is_some_and(project_visible) {
                    return Ok(());
                }
                Err(DbError::NotFound {
                    code: "qa_request_not_found",
                    message: format!("No QA request {req_id}"),
                })
            })
            .await;
            if let Err(err) = res {
                return Some(db_error_response(err, &b1));
            }
        }
        if let Some(rid) = rest.strip_suffix("/approve")
            && !rid.contains('/')
            && *method == Method::POST
        {
            let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let (approver_label, approver_kind) = match resolve_qa_approver(ctx) {
                Ok(pair) => pair,
                Err(r) => return Some(*r),
            };
            let expected_sha = match body.get("expectedPayloadSha256") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "expectedPayloadSha256 must be a string",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let req_id = rid.to_string();
            let res = run_db(ctx.db, move |db| {
                db.approve_qa_request_with_kind(
                    &req_id,
                    &approver_label,
                    approver_kind,
                    expected_sha.as_deref(),
                )
            })
            .await;
            return Some(match res {
                Ok(req) => {
                    if let Some(server_state) = ctx.server_state.as_ref() {
                        let first_mobile = req
                            .get("requiredPlatforms")
                            .and_then(Value::as_array)
                            .and_then(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .find(|p| matches!(*p, "ios" | "android"))
                            });
                        if let Some(platform) = first_mobile {
                            server_state.publish_qa_mobile_activity(
                                Some(platform),
                                None,
                                "qa_request",
                            );
                        }
                    }
                    json_response_opts(StatusCode::OK, &req, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(rid) = rest.strip_suffix("/discard")
            && !rid.contains('/')
            && *method == Method::POST
        {
            if let Err(r) = parse_json_body_or_empty_obj(ctx.body, ctx) {
                return Some(*r);
            }
            let req_id = rid.to_string();
            let res = run_db(ctx.db, move |db| db.discard_qa_request(&req_id)).await;
            return Some(match res {
                Ok(req) => json_response_opts(StatusCode::OK, &req, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !rest.contains('/') && *method == Method::GET {
            let req_id = rest.to_string();
            let res = run_db(ctx.db, move |db| db.get_qa_request(&req_id)).await;
            return Some(match res {
                Ok(req) => json_response_opts(StatusCode::OK, &req, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        let segs: Vec<&str> = rest.split('/').collect();
        if segs.len() == 6 && segs[1] == "jobs" && segs[4] == "artifacts" && *method == Method::GET
        {
            let att = match parse_qa_attempt_segment(segs[3], ctx) {
                Ok(n) => n,
                Err(r) => return Some(*r),
            };
            let (rid, plat, aid) = (
                segs[0].to_string(),
                segs[2].to_string(),
                segs[5].to_string(),
            );
            let res = run_db(ctx.db, move |db| {
                db.get_qa_artifact_path(&rid, &plat, att, &aid)
            })
            .await;
            let rel = match res {
                Ok(r) => r,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let qa_root = ctx.data_dir.join("qa-artifacts");
            let Ok(target) = resolve_contained_path(&qa_root, &rel) else {
                return Some(json_error_opts(
                    StatusCode::NOT_FOUND,
                    "artifact_not_found",
                    "QA artifact not found",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let Ok(bytes) = fs::read(target) else {
                return Some(json_error_opts(
                    StatusCode::NOT_FOUND,
                    "artifact_not_found",
                    "QA artifact not found",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let (ct, inline) = qa_artifact_response_content_type(segs[5], &bytes);
            let sha = sha256_lower_hex(&bytes);
            let disp = content_disposition_header(inline, segs[5]);
            let resp = Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, ct)
                .header(CONTENT_LENGTH, bytes.len().to_string())
                .header(CONTENT_DISPOSITION, disp)
                .header(HeaderName::from_static("x-content-sha256"), sha)
                .body(Full::new(Bytes::from(bytes)))
                .unwrap_or_else(|_| {
                    json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "response_build_failed",
                        "Failed to build artifact response",
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                });
            return Some(with_sandboxed_artifact_headers(resp));
        }
        if segs.len() == 4 && segs[1] == "jobs" && segs[3] == "rerun" && *method == Method::POST {
            if let Err(r) = parse_json_body_or_empty_obj(ctx.body, ctx) {
                return Some(*r);
            }
            let (rid, plat) = (segs[0].to_string(), segs[2].to_string());
            let plat_notify = plat.clone();
            let res = run_db(ctx.db, move |db| db.rerun_qa_job(&rid, &plat)).await;
            return Some(match res {
                Ok(attempt) => {
                    if matches!(plat_notify.as_str(), "ios" | "android")
                        && let Some(server_state) = ctx.server_state.as_ref()
                    {
                        server_state.publish_qa_mobile_activity(
                            Some(&plat_notify),
                            None,
                            "qa_rerun",
                        );
                    }
                    json_response_opts(StatusCode::CREATED, &attempt, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if segs.len() == 5 && segs[1] == "jobs" && segs[4] == "cancel" && *method == Method::POST {
            if let Err(r) = parse_json_body_or_empty_obj(ctx.body, ctx) {
                return Some(*r);
            }
            let att = match parse_qa_attempt_segment(segs[3], ctx) {
                Ok(n) => n,
                Err(r) => return Some(*r),
            };
            let (rid, plat) = (segs[0].to_string(), segs[2].to_string());
            let res = run_db(ctx.db, move |db| db.cancel_qa_attempt(&rid, &plat, att)).await;
            return Some(match res {
                Ok(attempt) => {
                    json_response_opts(StatusCode::OK, &attempt, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = path.strip_prefix("/qa-node/") {
        let caller = match resolve_qa_node_caller(method, ctx).await {
            Ok(c) => c,
            Err(resp) => return Some(*resp),
        };
        if rest.starts_with("jobs/") {
            let segs: Vec<&str> = rest.trim_start_matches("jobs/").split('/').collect();
            if segs.len() >= 5 && segs[3] == "artifacts" && *method == Method::PUT {
                if segs.len() != 5 {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid QA artifact path",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let att = match parse_qa_attempt_segment(segs[2], ctx) {
                    Ok(n) => n,
                    Err(r) => return Some(*r),
                };
                let (rid, plat, aid) = (
                    segs[0].to_string(),
                    segs[1].to_string(),
                    segs[4].to_string(),
                );
                if !is_safe_qa_path_segment(&rid)
                    || !is_safe_qa_path_segment(&plat)
                    || !is_safe_qa_path_segment(&aid)
                    || !matches!(plat.as_str(), "android" | "ios")
                {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid QA artifact path",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let query_params = parse_query_map(ctx.raw_query);
                let expected_lease_id = match query_params.get("leaseId") {
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            return Some(json_error_opts(
                                StatusCode::FORBIDDEN,
                                "lease_owner_mismatch",
                                "Artifact leaseId query parameter must not be empty.",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        Some(trimmed.to_string())
                    }
                    None => None,
                };
                if let QaNodeCaller::BoundSession {
                    ref session_id,
                    ref node_id,
                    ref allowed_project_ids,
                    ref allowed_platforms,
                    require_current_lease_owner,
                    ..
                } = caller
                {
                    let rid_own = rid.clone();
                    let plat_own = plat.clone();
                    let nid_own = node_id.clone();
                    let sid_own = session_id.clone();
                    let projs_own = allowed_project_ids.clone();
                    let plats_own = allowed_platforms.clone();
                    let lid_own = expected_lease_id.clone();
                    if let Err(err) = run_db(ctx.db, move |db| {
                        db.verify_qa_node_attempt_scope_and_owner(
                            &af_desk_db::qa_nodes_leases::QaNodeAttemptAccess {
                                request_id: &rid_own,
                                platform: &plat_own,
                                attempt: att,
                                node_id: &nid_own,
                                session_id: &sid_own,
                                allowed_project_ids: &projs_own,
                                allowed_platforms: &plats_own,
                                require_current_lease_owner,
                                expected_lease_id: lid_own.as_deref(),
                            },
                        )
                    })
                    .await
                    {
                        return Some(db_error_response(err, &b1));
                    }
                }
                if let Err(err) = validate_artifact_upload(ctx.content_type, &aid, ctx.body) {
                    return Some(json_error_opts(
                        err.status,
                        err.code,
                        &err.message,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if aid == af_desk_db::qa_nodes_leases::QA_SUMMARY_JSON_ARTIFACT_ID
                    && !serde_json::from_slice::<Value>(ctx.body).is_ok_and(|v| v.is_object())
                {
                    return Some(json_error_opts(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "invalid_summary_json",
                        "summary.json must be a JSON object",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let qa_root = ctx.data_dir.join("qa-artifacts");
                let rel = format!("{rid}/{plat}/{att}/{aid}");
                if fs::create_dir_all(&qa_root).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to store QA artifact",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let Ok(target) = resolve_contained_path(&qa_root, &rel) else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid QA artifact path",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let sha = sha256_lower_hex(ctx.body);
                let payload_bytes = ctx.body.len() as u64;
                let bytes_len = ctx.body.len() as i64;
                let max_file_bytes = parse_env_u64(QA_ARTIFACT_MAX_FILE_ENV, MAX_QA_ARTIFACT_BYTES);
                let max_job_bytes =
                    parse_env_u64(QA_ARTIFACT_MAX_JOB_ENV, MAX_QA_JOB_ARTIFACTS_BYTES);
                let max_total_bytes =
                    parse_env_u64(QA_ARTIFACT_MAX_TOTAL_ENV, MAX_QA_TOTAL_ARTIFACTS_BYTES);
                if payload_bytes > max_file_bytes {
                    return Some(json_error_opts(
                        StatusCode::INSUFFICIENT_STORAGE,
                        "artifact_too_large",
                        &format!(
                            "QA artifact exceeds maximum single-file size ({payload_bytes} > {max_file_bytes} bytes)"
                        ),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }

                let rid_meta = rid.clone();
                let plat_meta = plat.clone();
                let aid_meta = aid.clone();
                let existing_meta = match run_db(ctx.db, move |db| {
                    db.get_qa_artifact_meta(&rid_meta, &plat_meta, att, &aid_meta)
                })
                .await
                {
                    Ok(v) => v,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if let Some((prev_rel, prev_sha, prev_bytes)) = existing_meta {
                    if prev_sha.eq_ignore_ascii_case(&sha) && prev_bytes == bytes_len {
                        if !target.exists() {
                            if let QaNodeCaller::BoundSession {
                                ref session_id,
                                ref node_id,
                                ref allowed_project_ids,
                                ref allowed_platforms,
                                require_current_lease_owner: true,
                                ..
                            } = caller
                            {
                                if let IngressMode::EncryptedRemote { session } = ctx.ingress_mode
                                    && let Err(resp) =
                                        verify_encrypted_remote_hub_session(session, method, ctx)
                                {
                                    return Some(*resp);
                                }
                                let rid_r = rid.clone();
                                let plat_r = plat.clone();
                                let nid_r = node_id.clone();
                                let sid_r = session_id.clone();
                                let projs_r = allowed_project_ids.clone();
                                let plats_r = allowed_platforms.clone();
                                let lid_r = expected_lease_id.clone();
                                if let Err(err) = run_db(ctx.db, move |db| {
                                    db.verify_qa_node_attempt_scope_and_owner(
                                        &af_desk_db::qa_nodes_leases::QaNodeAttemptAccess {
                                            request_id: &rid_r,
                                            platform: &plat_r,
                                            attempt: att,
                                            node_id: &nid_r,
                                            session_id: &sid_r,
                                            allowed_project_ids: &projs_r,
                                            allowed_platforms: &plats_r,
                                            require_current_lease_owner: true,
                                            expected_lease_id: lid_r.as_deref(),
                                        },
                                    )
                                })
                                .await
                                {
                                    return Some(db_error_response(err, &b1));
                                }
                            }
                            let target_repair = target.clone();
                            let payload_repair = ctx.body.to_vec();
                            let sha_repair = sha.clone();
                            let repair_res = tokio::task::spawn_blocking(move || {
                                write_qa_artifact_atomic_durable(
                                    &target_repair,
                                    &payload_repair,
                                    &sha_repair,
                                )
                            })
                            .await
                            .unwrap_or(Err(ArtifactWriteError::Io));
                            if let Err(err) = repair_res {
                                return Some(match err {
                                    ArtifactWriteError::Conflict => json_error_opts(
                                        StatusCode::CONFLICT,
                                        "artifact_conflict",
                                        "QA artifact already exists on disk with a different digest",
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    ),
                                    ArtifactWriteError::Io => json_error_opts(
                                        StatusCode::INTERNAL_SERVER_ERROR,
                                        "write_failed",
                                        "Failed to store QA artifact",
                                        ctx.csp_host,
                                        ctx.skip_csp,
                                    ),
                                });
                            }
                        }
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &json!({
                                "requestId": rid,
                                "platform": plat,
                                "attempt": att,
                                "artifactId": aid,
                                "relativePath": prev_rel,
                                "sha256": prev_sha.to_ascii_lowercase(),
                                "bytes": prev_bytes,
                                "idempotent": true,
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    return Some(json_error_opts(
                        StatusCode::CONFLICT,
                        "artifact_conflict",
                        "QA artifact already exists with a different digest",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }

                let disk_guard_arc = ctx
                    .server_state
                    .as_ref()
                    .map(|srv| Arc::clone(&srv.batch3_state.disk_guard));
                let qa_root_disk = qa_root.clone();
                let disk_res = tokio::task::spawn_blocking(move || match disk_guard_arc {
                    Some(guard) => guard.ensure_free_space(&qa_root_disk, payload_bytes),
                    None => DiskGuard::new().ensure_free_space(&qa_root_disk, payload_bytes),
                })
                .await;
                match disk_res {
                    Ok(Ok(_)) => {}
                    Ok(Err(disk_err)) => {
                        return Some(json_error_opts(
                            StatusCode::INSUFFICIENT_STORAGE,
                            "insufficient_disk_space",
                            &disk_err.message,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    Err(_) => {
                        return Some(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "write_failed",
                            "Failed to store QA artifact",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }

                let rid_quota = rid.clone();
                let plat_quota = plat.clone();
                let (job_bytes, total_bytes) = match run_db(ctx.db, move |db| {
                    db.qa_artifact_bytes_totals(&rid_quota, &plat_quota, att)
                })
                .await
                {
                    Ok(v) => v,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if let Err((status, code, msg)) = check_qa_artifact_quotas(
                    payload_bytes,
                    job_bytes,
                    total_bytes,
                    max_file_bytes,
                    max_job_bytes,
                    max_total_bytes,
                ) {
                    return Some(json_error_opts(
                        status,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }

                let target_write = target.clone();
                let payload_write = ctx.body.to_vec();
                let sha_write = sha.clone();
                let write_res = tokio::task::spawn_blocking(move || {
                    write_qa_artifact_atomic_durable(&target_write, &payload_write, &sha_write)
                })
                .await
                .unwrap_or(Err(ArtifactWriteError::Io));
                let created_new_file = match write_res {
                    Ok(created) => created,
                    Err(ArtifactWriteError::Conflict) => {
                        return Some(json_error_opts(
                            StatusCode::CONFLICT,
                            "artifact_conflict",
                            "QA artifact already exists with a different digest",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    Err(ArtifactWriteError::Io) => {
                        return Some(json_error_opts(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "write_failed",
                            "Failed to store QA artifact",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let commit_guard = match &caller {
                    QaNodeCaller::BoundSession {
                        session_id,
                        node_id,
                        allowed_project_ids,
                        allowed_platforms,
                        require_current_lease_owner: true,
                        ..
                    } => Some((
                        node_id.clone(),
                        session_id.clone(),
                        allowed_project_ids.clone(),
                        allowed_platforms.clone(),
                        expected_lease_id.clone(),
                    )),
                    _ => None,
                };
                if commit_guard.is_some()
                    && let IngressMode::EncryptedRemote { session } = ctx.ingress_mode
                    && let Err(resp) = verify_encrypted_remote_hub_session(session, method, ctx)
                {
                    if created_new_file {
                        remove_uncommitted_qa_artifact_file(ctx.db, &target, rid, plat, att, aid)
                            .await;
                    }
                    return Some(*resp);
                }
                let rid_cleanup = rid.clone();
                let plat_cleanup = plat.clone();
                let aid_cleanup = aid.clone();
                let res = run_db(ctx.db, move |db| {
                    let input = QaArtifactInput {
                        request_id: &rid,
                        platform: &plat,
                        attempt: att,
                        artifact_id: &aid,
                        rel_path: &rel,
                        sha256: &sha,
                        bytes: bytes_len,
                    };
                    if let Some((nid_c, sid_c, projs_c, plats_c, lid_c)) = commit_guard {
                        db.record_qa_artifact_if_authorized(
                            input,
                            &af_desk_db::qa_nodes_leases::QaNodeAttemptAccess {
                                request_id: &rid,
                                platform: &plat,
                                attempt: att,
                                node_id: &nid_c,
                                session_id: &sid_c,
                                allowed_project_ids: &projs_c,
                                allowed_platforms: &plats_c,
                                require_current_lease_owner: true,
                                expected_lease_id: lid_c.as_deref(),
                            },
                        )
                    } else {
                        db.record_qa_artifact_idempotent(input)
                    }
                })
                .await;
                return Some(match res {
                    Ok(rec) => json_response_opts(StatusCode::OK, &rec, ctx.csp_host, ctx.skip_csp),
                    Err(err) => {
                        if created_new_file {
                            remove_uncommitted_qa_artifact_file(
                                ctx.db,
                                &target,
                                rid_cleanup,
                                plat_cleanup,
                                att,
                                aid_cleanup,
                            )
                            .await;
                        }
                        db_error_response(err, &b1)
                    }
                });
            }
            if segs.len() == 4 && *method == Method::POST {
                let att = match parse_qa_attempt_segment(segs[2], ctx) {
                    Ok(n) => n,
                    Err(r) => return Some(*r),
                };
                let (rid, plat, action) = (segs[0].to_string(), segs[1].to_string(), segs[3]);
                let mut body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                if let Err(resp) = bind_qa_node_body(&mut body, &caller, ctx) {
                    return Some(*resp);
                }
                if matches!(
                    action,
                    "heartbeat" | "started" | "report" | "cancel-ack" | "release"
                ) && let Err(resp) = require_bound_session_lease_and_ownership(
                    &caller,
                    &body,
                    Some(&rid),
                    Some(&plat),
                    Some(att),
                    ctx,
                )
                .await
                {
                    return Some(*resp);
                }
                let stale_probe = matches!(action, "report" | "heartbeat").then(|| {
                    (
                        Some(rid.clone()),
                        Some(plat.clone()),
                        Some(att),
                        body.clone(),
                    )
                });
                let res = match action {
                    "heartbeat" => {
                        run_db(ctx.db, move |db| {
                            db.heartbeat_qa_job_lease(Some(&rid), Some(&plat), Some(att), &body)
                        })
                        .await
                    }
                    "started" => {
                        run_db(ctx.db, move |db| {
                            db.start_qa_job_lease(Some(&rid), Some(&plat), Some(att), &body)
                        })
                        .await
                    }
                    "report" => {
                        let qa_root = ctx.data_dir.join("qa-artifacts");
                        run_db(ctx.db, move |db| {
                            db.report_qa_attempt_with_evidence_files(
                                Some(&rid),
                                Some(&plat),
                                Some(att),
                                &body,
                                &qa_root,
                            )
                        })
                        .await
                    }
                    "cancel-ack" => {
                        run_db(ctx.db, move |db| {
                            db.cancel_ack_qa_job_lease(Some(&rid), Some(&plat), Some(att), &body)
                        })
                        .await
                    }
                    "release" => {
                        run_db(ctx.db, move |db| {
                            db.release_qa_job_lease(Some(&rid), Some(&plat), Some(att), &body)
                        })
                        .await
                    }
                    _ => return None,
                };
                return Some(match res {
                    Ok(val) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                    Err(err) => qa_lease_error_response(ctx.db, err, stale_probe, &b1).await,
                });
            }
        }
        if *method == Method::POST {
            let mut body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(resp) = bind_qa_node_body(&mut body, &caller, ctx) {
                return Some(*resp);
            }
            if matches!(rest, "register" | "claim")
                && let Err(resp) =
                    enforce_bound_qa_node_allowlist(&mut body, &caller, rest == "claim", ctx)
            {
                return Some(*resp);
            }
            if rest == "claim"
                && let QaNodeCaller::BoundSession {
                    ref allowed_project_ids,
                    ..
                } = caller
                && allowed_project_ids.is_empty()
            {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "job": Value::Null }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let req_id = body
                .get("requestId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let plat = body
                .get("platform")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let att = body.get("attempt").and_then(Value::as_i64);
            if matches!(rest, "started" | "report" | "cancel-ack" | "release")
                && let Err(resp) = require_bound_session_lease_and_ownership(
                    &caller,
                    &body,
                    req_id.as_deref(),
                    plat.as_deref(),
                    att,
                    ctx,
                )
                .await
            {
                return Some(*resp);
            }
            if rest == "heartbeat"
                && body
                    .get("leaseId")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
                && let Err(resp) = require_bound_session_lease_and_ownership(
                    &caller,
                    &body,
                    req_id.as_deref(),
                    plat.as_deref(),
                    att,
                    ctx,
                )
                .await
            {
                return Some(*resp);
            }
            if rest == "claim"
                && crate::oncall_repro::is_oncall_repro_disabled()
                && let Some(obj) = body.as_object_mut()
            {
                obj.insert("excludeOncallRepro".to_string(), Value::Bool(true));
            }
            let stale_probe = matches!(rest, "report" | "heartbeat")
                .then(|| (req_id.clone(), plat.clone(), att, body.clone()));
            let res = match rest {
                "register" => run_db(ctx.db, move |db| db.register_qa_node(&body)).await,
                "heartbeat" => run_db(ctx.db, move |db| db.heartbeat_qa_node(&body)).await,
                "claim" => run_db(ctx.db, move |db| db.claim_qa_job(&body)).await,
                "started" => {
                    run_db(ctx.db, move |db| {
                        db.start_qa_job_lease(req_id.as_deref(), plat.as_deref(), att, &body)
                    })
                    .await
                }
                "report" => {
                    let qa_root = ctx.data_dir.join("qa-artifacts");
                    run_db(ctx.db, move |db| {
                        db.report_qa_attempt_with_evidence_files(
                            req_id.as_deref(),
                            plat.as_deref(),
                            att,
                            &body,
                            &qa_root,
                        )
                    })
                    .await
                }
                "cancel-ack" => {
                    run_db(ctx.db, move |db| {
                        db.cancel_ack_qa_job_lease(req_id.as_deref(), plat.as_deref(), att, &body)
                    })
                    .await
                }
                "release" => {
                    run_db(ctx.db, move |db| {
                        db.release_qa_job_lease(req_id.as_deref(), plat.as_deref(), att, &body)
                    })
                    .await
                }
                _ => return None,
            };
            return Some(match res {
                Ok(val) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                Err(err) => qa_lease_error_response(ctx.db, err, stale_probe, &b1).await,
            });
        }
    }

    None
}

type QaStaleLeaseProbe = (Option<String>, Option<String>, Option<i64>, Value);

async fn qa_lease_error_response(
    db: &Arc<DeskDb>,
    err: DbError,
    probe: Option<QaStaleLeaseProbe>,
    b1: &crate::routes_batch1::Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let (
        DbError::Conflict {
            code: "stale_lease",
            message,
        },
        Some((rid, plat, att, body)),
    ) = (&err, probe)
    else {
        return db_error_response(err, b1);
    };
    let cancel_requested = run_db(db, move |d| {
        d.qa_stale_lease_cancel_requested(rid.as_deref(), plat.as_deref(), att, &body)
    })
    .await
    .unwrap_or(false);
    if !cancel_requested {
        return db_error_response(err, b1);
    }
    json_response_opts(
        StatusCode::CONFLICT,
        &json!({
            "error": {
                "code": "stale_lease",
                "message": message,
                "cancelRequested": true,
            }
        }),
        b1.csp_host,
        b1.skip_csp,
    )
}

struct RemoteImageFailure {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl RemoteImageFailure {
    fn blocked(message: String) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "ssrf_blocked",
            message,
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "fetch_failed",
            message: message.into(),
        }
    }

    fn too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "too_large",
            message: "The image is too large".to_string(),
        }
    }
}

struct RemoteImageResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl RemoteImageResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

async fn handle_remote_image_grant(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(url_str) = body
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty() && u.len() <= MAX_REMOTE_IMAGE_URL_LEN)
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "url must be an http or https URL of at most 2048 characters",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let checked = url_str.to_string();
    let verdict = match tokio::time::timeout(
        Duration::from_secs(REMOTE_IMAGE_TIMEOUT_SECS),
        tokio::task::spawn_blocking(move || validate_ssrf_remote_image_url(&checked)),
    )
    .await
    {
        Ok(joined) => joined.unwrap_or_else(|_| Err("The image check did not finish".to_string())),
        Err(_) => {
            let failure = RemoteImageFailure::failed("The image timed out");
            return json_error_opts(
                failure.status,
                failure.code,
                &failure.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    if let Err(msg) = verdict {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "ssrf_blocked",
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let (id, expires_at) = ctx.state.issue_remote_image_grant(url_str.to_string());
    json_response_opts(
        StatusCode::OK,
        &json!({ "id": id, "expiresAt": expires_at }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_remote_image_fetch(id: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let Some(url_str) = ctx.state.take_remote_image_grant(id) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "image_not_found",
            "This image link has expired; load the image again",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    match fetch_remote_image(&url_str, ctx).await {
        Ok((content_type, bytes)) => {
            let response = Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, content_type)
                .header(CONTENT_LENGTH, bytes.len())
                .header(CONTENT_DISPOSITION, "inline")
                .header(CACHE_CONTROL, "private, max-age=3600")
                .header(http::header::REFERRER_POLICY, "no-referrer")
                .body(Full::new(Bytes::from(bytes)))
                .expect("remote image headers are valid");
            let mut response = with_sandboxed_artifact_headers(response);
            response.headers_mut().insert(
                http::header::CONTENT_SECURITY_POLICY,
                http::HeaderValue::from_static(REMOTE_IMAGE_CSP),
            );
            response
        }
        Err(failure) => json_error_opts(
            failure.status,
            failure.code,
            &failure.message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

async fn fetch_remote_automation_link(
    url: &str,
    is_gist_api: bool,
    ctx: &Batch2Context<'_>,
) -> Result<(String, Vec<u8>), RemoteImageFailure> {
    let max_bytes = if is_gist_api {
        4 * 1024 * 1024
    } else {
        1024 * 1024
    };
    let accept = if is_gist_api {
        "application/vnd.github+json"
    } else {
        "text/markdown, text/plain, application/json, application/zip, */*"
    };
    let response = tokio::time::timeout(
        Duration::from_secs(REMOTE_IMAGE_TIMEOUT_SECS),
        fetch_remote_response(url, ctx, true, 5, max_bytes, accept),
    )
    .await
    .unwrap_or_else(|_| Err(RemoteImageFailure::failed("The link download timed out")))?;
    if response.status != 200 {
        return Err(RemoteImageFailure::failed(format!(
            "Remote link answered {}",
            response.status
        )));
    }
    let ct = response.header("content-type").unwrap_or("").to_string();
    let declared = response
        .header("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if declared > max_bytes || response.body.len() > max_bytes {
        return Err(RemoteImageFailure::too_large());
    }
    Ok((ct, response.body))
}

async fn fetch_remote_image(
    url: &str,
    ctx: &Batch2Context<'_>,
) -> Result<(String, Vec<u8>), RemoteImageFailure> {
    tokio::time::timeout(
        Duration::from_secs(REMOTE_IMAGE_TIMEOUT_SECS),
        fetch_remote_image_hops(url, ctx),
    )
    .await
    .unwrap_or_else(|_| Err(RemoteImageFailure::failed("The image timed out")))
}

async fn fetch_remote_image_hops(
    url: &str,
    ctx: &Batch2Context<'_>,
) -> Result<(String, Vec<u8>), RemoteImageFailure> {
    let response = fetch_remote_response(
        url,
        ctx,
        false,
        MAX_REMOTE_IMAGE_REDIRECTS,
        MAX_REMOTE_IMAGE_BYTES,
        "image/*",
    )
    .await?;
    read_remote_image(response)
}

async fn fetch_remote_response(
    url: &str,
    ctx: &Batch2Context<'_>,
    https_only: bool,
    max_redirects: usize,
    max_bytes: usize,
    accept: &str,
) -> Result<RemoteImageResponse, RemoteImageFailure> {
    let mut target = url.to_string();
    let mut redirects = 0usize;
    loop {
        let checked = target.clone();
        tokio::task::spawn_blocking(move || validate_ssrf_remote_image_url(&checked))
            .await
            .map_err(|_| RemoteImageFailure::failed("The image check did not finish"))?
            .map_err(RemoteImageFailure::blocked)?;
        let parsed = Url::parse(&target).map_err(|_| RemoteImageFailure::failed("Invalid URL"))?;
        if https_only && parsed.scheme() != "https" {
            return Err(RemoteImageFailure::blocked(
                "Only https URLs are allowed".to_string(),
            ));
        }
        let connect_addr = remote_image_connect_addr(&parsed, ctx).await?;
        let response =
            run_remote_fetch_request(&parsed, connect_addr, ctx, https_only, max_bytes, accept)
                .await?;
        if (300..400).contains(&response.status)
            && let Some(location) = response.header("location")
        {
            if redirects >= max_redirects {
                return Err(RemoteImageFailure::failed(
                    "The image redirected too many times",
                ));
            }
            redirects += 1;
            target = remote_image_redirect_target(&parsed, location)?.to_string();
            continue;
        }
        return Ok(response);
    }
}

fn remote_image_redirect_target(current: &Url, location: &str) -> Result<Url, RemoteImageFailure> {
    let next = current
        .join(location)
        .map_err(|_| RemoteImageFailure::failed("The image redirected to an invalid URL"))?;
    if current.scheme() == "https" && next.scheme() == "http" {
        return Err(RemoteImageFailure::failed(
            "The image redirected from https to http",
        ));
    }
    Ok(next)
}

async fn remote_image_connect_addr(
    parsed: &Url,
    ctx: &Batch2Context<'_>,
) -> Result<SocketAddr, RemoteImageFailure> {
    let host = parsed
        .host_str()
        .ok_or_else(|| RemoteImageFailure::blocked("URL missing host".to_string()))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| RemoteImageFailure::blocked("URL missing port".to_string()))?;
    #[cfg(any(test, feature = "test-support"))]
    if let Some(addr) = ctx
        .state
        .remote_image_connect_override(&format!("{host}:{port}"))
    {
        return Ok(addr);
    }
    #[cfg(any(test, feature = "test-support"))]
    let resolved = ctx.state.remote_image_resolution(&format!("{host}:{port}"));
    #[cfg(not(any(test, feature = "test-support")))]
    let resolved: Option<Vec<SocketAddr>> = {
        let _ = ctx;
        None
    };
    let candidates: Vec<SocketAddr> = match (resolved, parsed.host()) {
        (Some(addrs), _) => addrs,
        (None, Some(Host::Ipv4(v4))) => vec![SocketAddr::new(IpAddr::V4(v4), port)],
        (None, Some(Host::Ipv6(v6))) => vec![SocketAddr::new(IpAddr::V6(v6), port)],
        (None, _) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| RemoteImageFailure::failed(format!("Couldn't resolve {host}")))?
            .collect(),
    };
    if candidates.iter().any(|sa| is_forbidden_ip(sa.ip())) {
        return Err(RemoteImageFailure::blocked(format!(
            "{host} is not on the public internet"
        )));
    }
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| RemoteImageFailure::failed(format!("Couldn't resolve {host}")))
}

async fn run_remote_fetch_request(
    parsed: &Url,
    connect_addr: SocketAddr,
    ctx: &Batch2Context<'_>,
    https_only: bool,
    max_bytes: usize,
    accept: &str,
) -> Result<RemoteImageResponse, RemoteImageFailure> {
    let host = parsed.host_str().unwrap_or_default();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let connect_ip = match connect_addr.ip() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    #[cfg(any(test, feature = "test-support"))]
    let has_test_override = ctx
        .state
        .remote_image_connect_override(&format!("{host}:{port}"))
        .is_some();
    #[cfg(not(any(test, feature = "test-support")))]
    let has_test_override = {
        let _ = ctx;
        false
    };
    let proto = if https_only && !has_test_override {
        "=https"
    } else {
        "=http,https"
    };
    let target_url = if has_test_override && https_only && parsed.scheme() == "https" {
        let mut rewritten = parsed.clone();
        let _ = rewritten.set_scheme("http");
        let _ = rewritten.set_port(Some(port));
        rewritten.to_string()
    } else {
        parsed.as_str().to_string()
    };
    let mut cmd = Command::new("curl");
    cmd.env_clear();
    if let Some(path_env) = std::env::var_os("PATH") {
        cmd.env("PATH", path_env);
    }
    cmd.arg("-q")
        .arg("--noproxy")
        .arg("*")
        .arg("--proto")
        .arg(proto)
        .arg("--globoff")
        .arg("--max-redirs")
        .arg("0")
        .arg("--request")
        .arg("GET")
        .arg("--max-time")
        .arg(REMOTE_IMAGE_TIMEOUT_SECS.to_string())
        .arg("--max-filesize")
        .arg(max_bytes.to_string())
        .arg("--connect-to")
        .arg(format!(
            "{host}:{port}:{connect_ip}:{}",
            connect_addr.port()
        ))
        .arg("-sS")
        .arg("--dump-header")
        .arg("-")
        .arg("-H")
        .arg(format!("Accept: {accept}"))
        .arg("-H")
        .arg("User-Agent: AgentFlow-Desk/1.0")
        .arg("--")
        .arg(target_url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|_| RemoteImageFailure::failed("The image download could not start"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| RemoteImageFailure::failed("The image download could not start"))?;
    let limit = MAX_REMOTE_IMAGE_HEADER_BYTES + max_bytes + 1;
    let mut buf = Vec::new();
    let read = stdout.take(limit as u64).read_to_end(&mut buf).await;
    if buf.len() >= limit {
        let _ = child.kill().await;
        return Err(RemoteImageFailure::too_large());
    }
    if read.is_err() {
        let _ = child.kill().await;
        return Err(RemoteImageFailure::failed("The image download was cut off"));
    }
    let status = child
        .wait()
        .await
        .map_err(|_| RemoteImageFailure::failed("The image download was cut off"))?;
    match status.code() {
        Some(0) => {}
        Some(63) => return Err(RemoteImageFailure::too_large()),
        Some(28) => return Err(RemoteImageFailure::failed("The image timed out")),
        _ => return Err(RemoteImageFailure::failed(format!("Couldn't reach {host}"))),
    }
    parse_remote_image_response(buf)
}

fn parse_remote_image_response(
    mut buf: Vec<u8>,
) -> Result<RemoteImageResponse, RemoteImageFailure> {
    let mut offset = 0usize;
    let mut informational = 0usize;
    loop {
        let header_len = buf[offset..]
            .windows(4)
            .take(MAX_REMOTE_IMAGE_HEADER_BYTES.saturating_sub(offset))
            .position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| RemoteImageFailure::failed("The image's server sent no headers"))?;
        let head = String::from_utf8_lossy(&buf[offset..offset + header_len]).into_owned();
        offset += header_len + 4;
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| RemoteImageFailure::failed("The image's server sent no status"))?;
        if (100..200).contains(&status) {
            informational += 1;
            if informational > MAX_REMOTE_IMAGE_INFORMATIONAL_BLOCKS {
                return Err(RemoteImageFailure::failed(
                    "The image's server sent too many informational responses",
                ));
            }
            continue;
        }
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        buf.drain(..offset);
        return Ok(RemoteImageResponse {
            status,
            headers,
            body: buf,
        });
    }
}

fn read_remote_image(
    response: RemoteImageResponse,
) -> Result<(String, Vec<u8>), RemoteImageFailure> {
    if response.status != 200 {
        return Err(RemoteImageFailure::failed(format!(
            "The image's server answered {}",
            response.status
        )));
    }
    let content_type = response
        .header("content-type")
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if !REMOTE_IMAGE_TYPES.contains(&content_type.as_str()) {
        return Err(RemoteImageFailure {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code: "not_an_image",
            message: "That URL isn't an image".to_string(),
        });
    }
    let declared = response
        .header("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if declared > MAX_REMOTE_IMAGE_BYTES || response.body.len() > MAX_REMOTE_IMAGE_BYTES {
        return Err(RemoteImageFailure::too_large());
    }
    Ok((content_type, response.body))
}

pub fn apply_issue_detail_comments(
    issue: &mut Value,
    prev_count: i64,
    detail: &Value,
    all_comments: &[Value],
) {
    let detail_count = detail
        .get("comments")
        .and_then(Value::as_i64)
        .unwrap_or(all_comments.len() as i64)
        .max(0);
    if let Some(obj) = issue.as_object_mut() {
        obj.insert("comments".into(), json!(detail_count));
    }
    if detail_count <= prev_count {
        return;
    }
    let Some((non_self, all_self)) =
        slice_new_issue_comments(detail_count, prev_count, all_comments)
    else {
        if let Some(obj) = issue.as_object_mut() {
            obj.insert("commentsUnverified".into(), json!(true));
            obj.insert("commentsCapExceeded".into(), json!(true));
        }
        return;
    };
    if let Some(obj) = issue.as_object_mut() {
        obj.insert("newComments".into(), Value::Array(non_self));
        if all_self {
            obj.insert("allCommentsSelf".into(), json!(true));
        }
    }
}

pub fn slice_new_issue_comments(
    new_count: i64,
    prev_count: i64,
    all_comments: &[Value],
) -> Option<(Vec<Value>, bool)> {
    let delta = usize::try_from(new_count.checked_sub(prev_count)?).ok()?;
    if delta == 0 || delta > all_comments.len() {
        return None;
    }
    let fresh_slice = &all_comments[all_comments.len() - delta..];
    let all_self = fresh_slice
        .iter()
        .all(|c| c.get("fromSelf").and_then(Value::as_bool) == Some(true));
    let mut non_self: Vec<Value> = fresh_slice
        .iter()
        .filter(|c| c.get("fromSelf").and_then(Value::as_bool) != Some(true))
        .cloned()
        .collect();
    if non_self.len() > 10 {
        non_self = non_self[non_self.len() - 10..].to_vec();
    }
    Some((non_self, all_self))
}

#[cfg(test)]
mod remote_image_tests {
    use super::{
        MAX_REMOTE_IMAGE_HEADER_BYTES, MAX_REMOTE_IMAGE_INFORMATIONAL_BLOCKS,
        parse_remote_image_response, remote_image_redirect_target,
    };
    use http::StatusCode;
    use url::Url;

    fn informational_then_png(blocks: usize) -> Vec<u8> {
        let mut buf = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(blocks);
        buf.extend_from_slice(
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 3\r\n\r\nPNG",
        );
        buf
    }

    #[test]
    fn remote_image_parser_caps_informational_blocks() {
        for blocks in [0, 2, MAX_REMOTE_IMAGE_INFORMATIONAL_BLOCKS] {
            let Ok(parsed) = parse_remote_image_response(informational_then_png(blocks)) else {
                panic!("{blocks} informational blocks must parse");
            };
            assert_eq!(parsed.status, 200);
            assert_eq!(parsed.header("content-type"), Some("image/png"));
            assert_eq!(parsed.body, b"PNG");
        }
        for blocks in [MAX_REMOTE_IMAGE_INFORMATIONAL_BLOCKS + 1, 16_000] {
            let Err(refused) = parse_remote_image_response(informational_then_png(blocks)) else {
                panic!("{blocks} informational blocks must be refused");
            };
            assert_eq!(refused.status, StatusCode::BAD_GATEWAY);
            assert_eq!(refused.code, "fetch_failed");
        }
    }

    #[test]
    fn remote_image_parser_caps_total_header_bytes_across_blocks() {
        let filler = format!(
            "X-Pad: {}\r\n",
            "a".repeat(MAX_REMOTE_IMAGE_HEADER_BYTES / 4)
        );
        let mut buf = Vec::new();
        for _ in 0..4 {
            buf.extend_from_slice(format!("HTTP/1.1 103 Early Hints\r\n{filler}\r\n").as_bytes());
        }
        buf.extend_from_slice(
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 3\r\n\r\nPNG",
        );
        let Err(refused) = parse_remote_image_response(buf) else {
            panic!("headers past the cap across blocks must be refused");
        };
        assert_eq!(refused.status, StatusCode::BAD_GATEWAY);
        assert_eq!(refused.code, "fetch_failed");
    }

    #[test]
    fn remote_image_redirect_refuses_https_to_http_downgrade() {
        let secure = Url::parse("https://img.example/a.png").expect("url");
        let refused = remote_image_redirect_target(&secure, "http://img.example/b.png")
            .expect_err("downgrade is refused");
        assert_eq!(refused.status, StatusCode::BAD_GATEWAY);
        assert_eq!(refused.code, "fetch_failed");
        assert_eq!(
            remote_image_redirect_target(&secure, "/c.png")
                .ok()
                .map(String::from),
            Some("https://img.example/c.png".to_string())
        );
        let plain = Url::parse("http://img.example/a.png").expect("url");
        assert_eq!(
            remote_image_redirect_target(&plain, "https://img.example/d.png")
                .ok()
                .map(String::from),
            Some("https://img.example/d.png".to_string())
        );
        assert_eq!(
            remote_image_redirect_target(&plain, "http://img.example/e.png")
                .ok()
                .map(String::from),
            Some("http://img.example/e.png".to_string())
        );
    }
}

#[cfg(test)]
mod merge_head_sha_tests {
    use super::{MergeHeadShaError, parse_merge_head_sha};
    use serde_json::json;

    #[test]
    fn parse_merge_head_sha_requires_matching_non_empty_sha() {
        for missing in [
            json!({}),
            json!({ "sha": null }),
            json!({ "headSha": null }),
            json!({ "sha": "", "headSha": "   " }),
            json!({ "sha": "   " }),
            json!({ "headSha": "" }),
        ] {
            assert!(
                matches!(
                    parse_merge_head_sha(&missing),
                    Err(MergeHeadShaError::Missing)
                ),
                "expected Missing for {missing}"
            );
        }

        for invalid in [
            json!({ "sha": "--flag-injection" }),
            json!({ "sha": "abc def" }),
            json!({ "sha": 123 }),
            json!({ "headSha": true }),
            json!({ "sha": "aaa111", "headSha": "bbb222" }),
        ] {
            assert!(
                matches!(
                    parse_merge_head_sha(&invalid),
                    Err(MergeHeadShaError::Invalid(_))
                ),
                "expected Invalid for {invalid}"
            );
        }

        assert!(matches!(
            parse_merge_head_sha(&json!({ "sha": "deadbeef" })),
            Ok(s) if s == "deadbeef"
        ));
        assert!(matches!(
            parse_merge_head_sha(&json!({ "headSha": "  cafe1234  " })),
            Ok(s) if s == "cafe1234"
        ));
        assert!(matches!(
            parse_merge_head_sha(&json!({ "sha": "DEADBEEF", "headSha": "deadbeef" })),
            Ok(s) if s == "DEADBEEF"
        ));
        assert!(matches!(
            parse_merge_head_sha(&json!({ "sha": "", "headSha": "deadbeef" })),
            Ok(s) if s == "deadbeef"
        ));
    }
}

#[cfg(all(test, unix))]
mod qa_git_head_resolution_tests {
    use super::{QaCommitShaError, resolve_qa_git_head_sha_with_program};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn resolve_qa_git_head_sha_times_out_and_reaps_descendant_process_group() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("af-qa-git-timeout-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("mkdir");
        let pid_file = dir.join("grandchild.pid");
        let script = dir.join("slow-git.sh");
        let body = format!(
            "#!/bin/sh\nsleep 10 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        );
        fs::write(&script, body).expect("write script");
        let mut perms = fs::metadata(&script).expect("stat script").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).expect("chmod script");

        let res = resolve_qa_git_head_sha_with_program(
            script.as_os_str(),
            dir.to_str().expect("utf8"),
            Duration::from_millis(300),
        )
        .await;
        assert_eq!(res, Err(QaCommitShaError::Timeout));

        let read_deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        let pid = loop {
            if let Ok(raw) = fs::read_to_string(&pid_file)
                && let Ok(parsed) = raw.trim().parse::<u32>()
                && parsed > 1
            {
                break parsed;
            }
            assert!(
                tokio::time::Instant::now() < read_deadline,
                "grandchild pid file was not written before timeout"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        };

        let dead_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while crate::lock::is_pid_alive(pid) {
            assert!(
                tokio::time::Instant::now() < dead_deadline,
                "descendant pid {pid} remained alive after timeout"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resolve_qa_git_head_sha_times_out_when_descendant_holds_stdout_pipe_open() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("af-qa-git-pipe-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("mkdir");
        let pid_file = dir.join("pipe-holder.pid");
        let script = dir.join("pipe-holder.sh");
        let body = format!(
            "#!/bin/sh\nsleep 10 &\necho $! > '{}'\nexit 0\n",
            pid_file.display()
        );
        fs::write(&script, body).expect("write script");
        let mut perms = fs::metadata(&script).expect("stat script").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).expect("chmod script");

        let started = tokio::time::Instant::now();
        let res = resolve_qa_git_head_sha_with_program(
            script.as_os_str(),
            dir.to_str().expect("utf8"),
            Duration::from_millis(300),
        )
        .await;
        assert_eq!(res, Err(QaCommitShaError::Timeout));
        assert!(started.elapsed() < Duration::from_secs(3));

        let raw = fs::read_to_string(&pid_file).expect("pipe holder pid file must exist");
        let pid = raw.trim().parse::<u32>().expect("valid pipe holder pid");
        let dead_deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while crate::lock::is_pid_alive(pid) {
            assert!(
                tokio::time::Instant::now() < dead_deadline,
                "pipe holder pid {pid} remained alive after timeout"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
