use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_protocol::a2ui_express::{A2UiReplayMode, A2UiSurfaceIssuer};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::json;

use super::install::{
    ApprovalOrigin, InstallApprovalRequest, InstallPreviewInput, LspLanguage,
    is_local_desktop_owner_actor,
};
use super::proposal_card::{
    AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID, LSP_ACTION_APPROVE, LSP_ACTION_CANCEL,
    LSP_ACTION_CONTINUE_WITHOUT, LSP_ACTION_DEFER, LSP_ACTION_REDISCOVER,
    LspProposalActionAuthInput, authorize_lsp_install_proposal_action,
    compile_lsp_install_proposal_card, server_approval_record_from_intent,
};
use super::{LspError, LspManager, LspReadRequest};
use crate::auth::IngressMode;
use crate::boot_hold::boot_hold_response;
use crate::config::HostMode;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub struct LspRouteContext<'a> {
    pub manager: &'a Arc<LspManager>,
    pub host_mode: HostMode,
    pub ingress_mode: &'a IngressMode,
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
struct InstallActionBody {
    action: String,
    approval_id: Option<String>,
    intent_hash: Option<String>,
    language: Option<LspLanguage>,
    origin: Option<ApprovalOrigin>,
    surface_issuer: Option<String>,
    replay_mode: Option<String>,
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

    if !matches!(ctx.ingress_mode, IngressMode::Local) || !is_local_desktop_owner_actor(ctx.actor) {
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
                Ok(intent) => {
                    let state = ctx.manager.installs().state_for(intent.language);
                    let last_error = ctx.manager.installs().last_error_for(intent.language);
                    match compile_lsp_install_proposal_card(&intent, state, last_error.as_deref()) {
                        Ok(card) => Some(json_response_opts(
                            StatusCode::OK,
                            &json!({ "proposal": intent, "proposalCard": card }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )),
                        Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
                    }
                }
                Err(err) => Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            }
        }
        (&Method::POST, "install/action") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            if let Err(err) = ctx.manager.ensure_operational_for_route().await {
                return Some(error_response(err, ctx.csp_host, ctx.skip_csp));
            }
            let req: InstallActionBody = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_lsp_request",
                        &format!("Invalid install action payload: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            Some(handle_install_action(ctx, req).await)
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

fn parse_replay_mode(raw: Option<&str>) -> A2UiReplayMode {
    match raw.map(str::trim) {
        None | Some("") | Some("live") => A2UiReplayMode::Live,
        Some(_) => A2UiReplayMode::ReadOnlyReplay,
    }
}

fn parse_surface_issuer(raw: Option<&str>) -> A2UiSurfaceIssuer {
    match raw.map(str::trim) {
        None
        | Some("")
        | Some(AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID)
        | Some("host_template:af.lsp.install_proposal") => {
            A2UiSurfaceIssuer::host_template(AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID)
                .unwrap_or(A2UiSurfaceIssuer::UntrustedModel)
        }
        Some(_) => A2UiSurfaceIssuer::UntrustedModel,
    }
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

async fn handle_install_action(
    ctx: &LspRouteContext<'_>,
    req: InstallActionBody,
) -> Response<Full<Bytes>> {
    let replay_mode = parse_replay_mode(req.replay_mode.as_deref());
    if replay_mode == A2UiReplayMode::ReadOnlyReplay {
        return error_response(
            LspError::new(
                StatusCode::FORBIDDEN,
                "lsp_replay_read_only",
                "Replayed A2UI surfaces cannot execute LSP install actions",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let surface_issuer = parse_surface_issuer(req.surface_issuer.as_deref());
    if matches!(surface_issuer, A2UiSurfaceIssuer::UntrustedModel) {
        return error_response(
            LspError::new(
                StatusCode::FORBIDDEN,
                "lsp_untrusted_surface_issuer",
                "Model-authored or untrusted A2UI cards cannot execute LSP install actions",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let binding = ctx.manager.install_binding_for(ctx.actor);
    match req.action.as_str() {
        LSP_ACTION_APPROVE => {
            let Some(approval_id) = req
                .approval_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "approvalId is required for lsp.install.approve",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            let Some(intent_hash) = req
                .intent_hash
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "intentHash is required for lsp.install.approve",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            let origin = req.origin.unwrap_or(ApprovalOrigin::Owner);
            let pending = ctx.manager.installs().peek_pending_intent(&approval_id);
            let server_record = pending
                .as_ref()
                .map(|intent| server_approval_record_from_intent(intent, LSP_ACTION_APPROVE));
            if let Err(err) = authorize_lsp_install_proposal_action(
                &LspProposalActionAuthInput {
                    actor: ctx.actor,
                    ingress_mode: ctx.ingress_mode,
                    surface_issuer,
                    replay_mode,
                    action_name: LSP_ACTION_APPROVE,
                    expected_owner_id: &binding.owner,
                    expected_host_id: &binding.host,
                    expected_root_path: &binding.root,
                    current_policy_generation: binding.policy_generation,
                    expected_artifact_sha256: pending
                        .as_ref()
                        .map(|intent| intent.source.sha256.as_str()),
                    now_ms: current_epoch_ms(),
                },
                server_record.as_ref(),
            ) {
                return error_response(err, ctx.csp_host, ctx.skip_csp);
            }
            match ctx
                .manager
                .installs()
                .approve_and_install(
                    &binding,
                    InstallApprovalRequest {
                        approval_id,
                        intent_hash,
                        origin,
                    },
                )
                .await
            {
                Ok(outcome) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "action": LSP_ACTION_APPROVE, "outcome": outcome }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
            }
        }
        LSP_ACTION_DEFER => {
            let Some(approval_id) = req
                .approval_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "approvalId is required for lsp.install.defer",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            match ctx.manager.installs().defer_install(&binding, approval_id) {
                Ok(state) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "action": LSP_ACTION_DEFER,
                        "deferred": true,
                        "installed": false,
                        "state": state,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
            }
        }
        LSP_ACTION_CONTINUE_WITHOUT => {
            match ctx.manager.installs().continue_without_lsp(
                &binding,
                req.approval_id.as_deref(),
                req.language,
            ) {
                Ok(state) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "action": LSP_ACTION_CONTINUE_WITHOUT,
                        "continueWithoutLsp": true,
                        "fallback": "Read/Grep/Glob",
                        "installed": false,
                        "state": state,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
            }
        }
        LSP_ACTION_CANCEL => {
            let Some(approval_id) = req
                .approval_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "approvalId is required for lsp.install.cancel",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            match ctx.manager.installs().cancel_install(approval_id) {
                Ok(state) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "action": LSP_ACTION_CANCEL,
                        "cancelled": true,
                        "installed": false,
                        "state": state,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
            }
        }
        LSP_ACTION_REDISCOVER => match ctx.manager.rediscover().await {
            Ok(snapshot) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "action": LSP_ACTION_REDISCOVER,
                    "installed": false,
                    "status": snapshot,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
        },
        other => json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_lsp_action",
            &format!("Unsupported LSP install card action `{other}`"),
            ctx.csp_host,
            ctx.skip_csp,
        ),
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
