use std::sync::Arc;

use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::json;

use super::install::{
    InstallApprovalRequest, InstallPreviewInput, LspLanguage, is_local_desktop_owner_actor,
};
use super::swarm_advisory::{SwarmAdvisoryRequest, evaluate_swarm_advisory};
use super::{LspError, LspManager, LspReadRequest};
use crate::boot_hold::boot_hold_response;
use crate::config::HostMode;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub struct LspRouteContext<'a> {
    pub manager: &'a Arc<LspManager>,
    pub host_mode: HostMode,
    pub actor: &'a str,
    pub body: &'a [u8],
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelInstallBody {
    approval_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShutdownInstanceBody {
    language: Option<LspLanguage>,
    worktree_root: Option<String>,
}

pub async fn try_handle_lsp(
    method: &Method,
    decoded_path: &str,
    ctx: &LspRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = if decoded_path == "/api/lsp" {
        ""
    } else {
        decoded_path.strip_prefix("/api/lsp/")?
    };

    if !is_local_desktop_owner_actor(ctx.actor) {
        return Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "LSP endpoints require local desktop owner authorization",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    match (method, sub) {
        (&Method::GET, "status") => {
            let snapshot = ctx.manager.status().await;
            Some(json_response_opts(
                StatusCode::OK,
                &snapshot,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "rediscover") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            match ctx.manager.rediscover().await {
                Ok(snapshot) => Some(json_response_opts(
                    StatusCode::OK,
                    &snapshot,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "query") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            let req: LspReadRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid LSP query payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            match ctx.manager.query(req).await {
                Ok(reply) => Some(json_response_opts(
                    StatusCode::OK,
                    &reply,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "swarm-advisory") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            if let Err(err) = ctx.manager.ensure_operational_for_route().await {
                return Some(error_response(err, ctx.csp_host, ctx.skip_csp));
            }
            let req: SwarmAdvisoryRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid swarm advisory payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            match evaluate_swarm_advisory(ctx.manager, req).await {
                Ok(advisory) => Some(json_response_opts(
                    StatusCode::OK,
                    &advisory,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "install/preview") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            if let Err(err) = ctx.manager.ensure_operational_for_route().await {
                return Some(error_response(err, ctx.csp_host, ctx.skip_csp));
            }
            let input: InstallPreviewInput = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid install preview payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let binding = ctx.manager.install_binding_for(ctx.actor);
            match ctx.manager.installs().preview_install(&binding, input) {
                Ok(intent) => Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "proposal": intent }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "install/approve") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            if let Err(err) = ctx.manager.ensure_operational_for_route().await {
                return Some(error_response(err, ctx.csp_host, ctx.skip_csp));
            }
            let req: InstallApprovalRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid install approval payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let binding = ctx.manager.install_binding_for(ctx.actor);
            match ctx
                .manager
                .installs()
                .approve_and_install(&binding, req)
                .await
            {
                Ok(outcome) => Some(json_response_opts(
                    StatusCode::OK,
                    &outcome,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "install/cancel") => {
            let body: CancelInstallBody = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid cancel payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            match ctx.manager.installs().cancel_install(&body.approval_id) {
                Ok(state) => Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "cancelled": true, "state": state }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "shutdown") => {
            let body: ShutdownInstanceBody = if ctx.body.is_empty() {
                ShutdownInstanceBody {
                    language: None,
                    worktree_root: None,
                }
            } else {
                match serde_json::from_slice(ctx.body) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_lsp_request",
                            &format!("Invalid shutdown payload: {err}"),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
            };
            match (body.language, body.worktree_root.as_deref()) {
                (Some(lang), Some(root)) => match ctx.manager.shutdown_instance(lang, root).await {
                    Ok(stopped) => Some(json_response_opts(
                        StatusCode::OK,
                        &json!({ "stopped": stopped }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )),
                    Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
                },
                (None, None) => {
                    ctx.manager.shutdown().await;
                    Some(json_response_opts(
                        StatusCode::OK,
                        &json!({ "stoppedAll": true }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                _ => Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "Specify both language and worktreeRoot, or omit both to stop all instances",
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
            }
        }
        _ => None,
    }
}

fn error_response(err: LspError, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    if let Some(fallback) = err.fallback {
        let body = json!({
            "error": {
                "code": err.code,
                "message": err.message,
                "fallback": fallback,
            }
        });
        return json_response_opts(err.status, &body, csp_host, skip_csp);
    }
    json_error_opts(err.status, err.code, &err.message, csp_host, skip_csp)
}
