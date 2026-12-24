use std::sync::Arc;

use af_desk_db::DeskDb;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;

use crate::approved_recall::recall_scope_unverified;
use crate::computer_use::protocol::{
    ComputerActionRequest, ComputerTakeoverRequest, OpenPermissionsRequest, PermissionResetScope,
    ResetPermissionsRequest,
};
use crate::computer_use::{ComputerRouteError, ComputerUseManager};
use crate::event_hub::Batch4State;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub struct ComputerHttpContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub computer_use: &'a Arc<ComputerUseManager>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub body: &'a [u8],
}

pub async fn try_handle_computer_http(
    method: &Method,
    decoded_path: &str,
    ctx: &ComputerHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if decoded_path == "/api/computer/status" && *method == Method::GET {
        let scope = crate::mobile_project_guard::read_scope(&recall_scope_unverified());
        return Some(match ctx.computer_use.status(ctx.db, scope).await {
            Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
            Err(err) => route_error_response(err, ctx),
        });
    }

    if decoded_path == "/api/computer/permissions/open" && *method == Method::POST {
        let req: OpenPermissionsRequest = match serde_json::from_slice(ctx.body) {
            Ok(parsed) => parsed,
            Err(err) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request_body",
                    &format!("Invalid permissions open request: {err}"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        return Some(match ctx.computer_use.open_permissions(req.pane).await {
            Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
            Err(err) => route_error_response(err, ctx),
        });
    }

    if decoded_path == "/api/computer/permissions/reset" && *method == Method::POST {
        let scope = if ctx.body.iter().all(u8::is_ascii_whitespace) {
            PermissionResetScope::All
        } else {
            let req: ResetPermissionsRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request_body",
                        &format!("Invalid permissions reset request: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            req.scope.unwrap_or(PermissionResetScope::All)
        };
        let resp = ctx.computer_use.reset_permissions(scope).await;
        return Some(json_response_opts(
            StatusCode::OK,
            &resp,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if *method == Method::POST
        && let Some(rest) = decoded_path.strip_prefix("/api/bots/")
    {
        if let Some(bot_id) = rest.strip_suffix("/computer/action")
            && !bot_id.is_empty()
            && !bot_id.contains('/')
        {
            let req: ComputerActionRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request_body",
                        &format!("Invalid computer action request: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            return Some(
                match ctx
                    .computer_use
                    .execute_action(ctx.db, ctx.realtime, bot_id, req)
                    .await
                {
                    Ok(resp) => {
                        json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => route_error_response(err, ctx),
                },
            );
        }

        if let Some(bot_id) = rest.strip_suffix("/computer/takeover")
            && !bot_id.is_empty()
            && !bot_id.contains('/')
        {
            let req: ComputerTakeoverRequest = match serde_json::from_slice(ctx.body) {
                Ok(parsed) => parsed,
                Err(err) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request_body",
                        &format!("Invalid computer takeover request: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            return Some(
                match ctx
                    .computer_use
                    .handle_takeover(ctx.db, bot_id, req.mode)
                    .await
                {
                    Ok(resp) => {
                        json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => route_error_response(err, ctx),
                },
            );
        }

        if let Some(bot_id) = rest.strip_suffix("/computer/stop")
            && !bot_id.is_empty()
            && !bot_id.contains('/')
        {
            return Some(match ctx.computer_use.stop_bot(ctx.db, bot_id).await {
                Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
                Err(err) => route_error_response(err, ctx),
            });
        }
    }

    None
}

fn route_error_response(
    err: ComputerRouteError,
    ctx: &ComputerHttpContext<'_>,
) -> Response<Full<Bytes>> {
    match err {
        ComputerRouteError::BadRequest { code, message } => json_error_opts(
            StatusCode::BAD_REQUEST,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        ComputerRouteError::NotFound { code, message } => json_error_opts(
            StatusCode::NOT_FOUND,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        ComputerRouteError::Conflict { code, message } => json_error_opts(
            StatusCode::CONFLICT,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        ComputerRouteError::Internal { code, message } => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            code,
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}
