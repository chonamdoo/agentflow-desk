use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_protocol::a2ui_express::{A2UiReplayMode, A2UiSurfaceIssuer};
use af_protocol::lsp_document::LspDocumentIdentity;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::json;

use super::install::{
    ApprovalOrigin, InstallApprovalRequest, InstallPreviewInput, IssuedProposalSurface,
    LspLanguage, PendingProposalSnapshot, is_local_desktop_owner_actor,
};
use super::proposal_card::{
    AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID, LSP_ACTION_APPROVE, LSP_ACTION_CANCEL,
    LSP_ACTION_CONTINUE_WITHOUT, LSP_ACTION_DEFER, LSP_ACTION_REDISCOVER,
    LspProposalActionAuthInput, authorize_lsp_install_proposal_action,
    compile_lsp_install_proposal_card, server_approval_record_from_intent,
};
use super::swarm_advisory::{SwarmAdvisoryRequest, evaluate_swarm_advisory};
use super::{CanonicalWorktreeRoot, LspError, LspManager, LspReadRequest};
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstallActionBody {
    action: String,
    surface_id: String,
    approval_id: Option<String>,
    intent_hash: Option<String>,
    language: Option<LspLanguage>,
    origin: Option<ApprovalOrigin>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShutdownInstanceBody {
    language: Option<LspLanguage>,
    worktree_root: Option<String>,
}

fn extract_worktree_root_from_query(
    query: Option<&str>,
) -> Result<Option<CanonicalWorktreeRoot>, LspError> {
    let Some(raw) = query else {
        return Ok(None);
    };
    for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
        if k == "worktreeRoot" {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return CanonicalWorktreeRoot::parse(trimmed).map(Some);
            }
        }
    }
    Ok(None)
}

#[cfg(any(test, feature = "test-support"))]
pub async fn try_handle_lsp(
    method: &Method,
    decoded_path: &str,
    ctx: &LspRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    try_handle_lsp_with_query(method, decoded_path, None, ctx).await
}

pub async fn try_handle_lsp_with_query(
    method: &Method,
    decoded_path: &str,
    query: Option<&str>,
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
            let worktree = match extract_worktree_root_from_query(query) {
                Ok(root) => root,
                Err(err) => return Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let binding = if matches!(ctx.host_mode, HostMode::BootHold) {
                None
            } else {
                Some(ctx.manager.install_binding_for(ctx.actor))
            };
            let snapshot = ctx
                .manager
                .status_for_worktree_with_binding(
                    worktree.as_ref().map(CanonicalWorktreeRoot::path),
                    binding.as_ref(),
                )
                .await;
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
            let worktree = match extract_worktree_root_from_query(query) {
                Ok(root) => root,
                Err(err) => return Some(error_response(err, ctx.csp_host, ctx.skip_csp)),
            };
            let binding = ctx.manager.install_binding_for(ctx.actor);
            match ctx
                .manager
                .rediscover_for_worktree_with_binding(
                    worktree.as_ref().map(CanonicalWorktreeRoot::path),
                    Some(&binding),
                )
                .await
            {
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
        (&Method::POST, "document/verify") => {
            if matches!(ctx.host_mode, HostMode::BootHold) {
                return Some(boot_hold_response(ctx.csp_host, ctx.skip_csp));
            }
            let expected = ctx
                .body
                .trim_ascii_start()
                .starts_with(b"{")
                .then(|| serde_json::from_slice::<LspDocumentIdentity>(ctx.body));
            let Some(Ok(expected)) = expected else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_lsp_request",
                    "Invalid LSP document identity payload",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            match ctx.manager.verify_document(&expected).await {
                Ok(held) => Some(json_response_opts(
                    StatusCode::OK,
                    &held,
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
                Ok(intent) => {
                    let state = ctx.manager.installs().state_for(intent.language);
                    let last_error = ctx.manager.installs().last_error_for(intent.language);
                    match compile_lsp_install_proposal_card(&intent, state, last_error.as_deref()) {
                        Ok(card) => {
                            ctx.manager.installs().register_issued_surface_with_card(
                                IssuedProposalSurface {
                                    surface_id: card.surface_id.clone(),
                                    template_id: card.template_id.clone(),
                                    approval_id: intent.approval_id.clone(),
                                    owner: intent.owner.clone(),
                                    host: intent.host.clone(),
                                    root: intent.root.clone(),
                                    policy_generation: intent.policy_generation,
                                    expires_at_ms: intent.expires_at_ms,
                                    replay_only: false,
                                },
                                intent.language,
                                card.clone(),
                            );
                            Some(json_response_opts(
                                StatusCode::OK,
                                &PendingProposalSnapshot {
                                    proposal: intent,
                                    proposal_card: card,
                                },
                                ctx.csp_host,
                                ctx.skip_csp,
                            ))
                        }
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
    let surface_id = req.surface_id.trim();
    if surface_id.is_empty() {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_lsp_request",
            "surfaceId is required for /api/lsp/install/action",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Some(issued_surface) = ctx.manager.installs().lookup_issued_surface(surface_id) else {
        return error_response(
            LspError::new(
                StatusCode::FORBIDDEN,
                "lsp_untrusted_surface_issuer",
                "Model-authored or untrusted A2UI cards cannot execute LSP install actions",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if issued_surface.replay_only {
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
    let now_i64 = current_epoch_ms();
    let now_u64 = u64::try_from(now_i64).unwrap_or(0);
    if issued_surface.expires_at_ms <= now_u64 {
        return error_response(
            LspError::new(
                StatusCode::CONFLICT,
                "lsp_approval_expired_or_consumed",
                "Issued LSP install proposal surface has expired",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let surface_issuer = if issued_surface.template_id == AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID {
        A2UiSurfaceIssuer::HostTemplate {
            template_id: AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID.to_string(),
        }
    } else {
        A2UiSurfaceIssuer::UntrustedModel
    };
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
    let replay_mode = A2UiReplayMode::Live;

    let binding = ctx.manager.install_binding_for(ctx.actor);
    if issued_surface.owner != binding.owner
        || issued_surface.host != binding.host
        || issued_surface.root != binding.root
        || issued_surface.policy_generation != binding.policy_generation
    {
        return error_response(
            LspError::new(
                StatusCode::CONFLICT,
                "lsp_approval_binding_mismatch",
                "Issued LSP install proposal surface does not match current server binding",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Some(req_approval_id) = req
        .approval_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && req_approval_id != issued_surface.approval_id
    {
        return error_response(
            LspError::new(
                StatusCode::CONFLICT,
                "lsp_approval_binding_mismatch",
                "Submitted approvalId does not match the server-issued proposal surface",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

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
            let Some(origin) = req.origin else {
                return error_response(
                    LspError::new(
                        StatusCode::FORBIDDEN,
                        "owner_approval_required",
                        "Explicit owner approval origin is required for lsp.install.approve",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            if origin != ApprovalOrigin::Owner {
                return error_response(
                    LspError::new(
                        StatusCode::FORBIDDEN,
                        "owner_approval_required",
                        "Only explicit owner origin may execute lsp.install.approve",
                    ),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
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
                    now_ms: now_i64,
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
            let approval_id = req
                .approval_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(issued_surface.approval_id.as_str());
            match ctx.manager.installs().continue_without_lsp(
                &binding,
                Some(approval_id),
                req.language,
            ) {
                Ok(state) => {
                    ctx.manager.installs().mark_surface_replay_only(surface_id);
                    json_response_opts(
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
                    )
                }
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
                Ok(state) => {
                    ctx.manager.installs().mark_surface_replay_only(surface_id);
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "action": LSP_ACTION_CANCEL,
                            "cancelled": true,
                            "installed": false,
                            "state": state,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => error_response(err, ctx.csp_host, ctx.skip_csp),
            }
        }
        LSP_ACTION_REDISCOVER => match ctx
            .manager
            .rediscover_for_worktree_with_binding(None, Some(&binding))
            .await
        {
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
