use af_desk_db::{
    ERR_INVALID_CHECKLIST_INPUT, UpsertBotResultChecklistItemInput, is_valid_checklist_id,
};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::Value;

use crate::batch1_context::db_error_response;
use crate::http_primitives::run_db;
use crate::http_primitives::{SCOPE_MOBILE_READONLY, SCOPE_QA_NODE};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PatchChecklistItemBody {
    checked: bool,
    #[serde(default)]
    conversation_id: Option<String>,
}

enum ChecklistRoute {
    GetBlock { block_id: String },
    PatchItem { block_id: String, item_id: String },
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn decode_checklist_segment(
    raw: &str,
    field: &str,
    ctx: &Batch3Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes()).map_err(|()| {
        Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            ERR_INVALID_CHECKLIST_INPUT,
            &format!("Invalid percent-encoding in {field}."),
            ctx.csp_host,
            ctx.skip_csp,
        ))
    })?;
    if !is_valid_checklist_id(&decoded) {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            ERR_INVALID_CHECKLIST_INPUT,
            &format!("{field} must be 1..=128 ASCII characters in [A-Za-z0-9._:-]."),
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    Ok(decoded)
}

fn match_route(
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Result<ChecklistRoute, Box<Response<Full<Bytes>>>>> {
    let rest = tail.strip_prefix("result-checklists/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [raw_block_id] => Some(
            decode_checklist_segment(raw_block_id, "blockId", ctx)
                .map(|block_id| ChecklistRoute::GetBlock { block_id }),
        ),
        [raw_block_id, "items", raw_item_id] => Some(
            decode_checklist_segment(raw_block_id, "blockId", ctx).and_then(|block_id| {
                let item_id = decode_checklist_segment(raw_item_id, "itemId", ctx)?;
                Ok(ChecklistRoute::PatchItem { block_id, item_id })
            }),
        ),
        _ => None,
    }
}

async fn enforce_bot_checklist_access(
    bot_id: &str,
    is_write: bool,
    ctx: &Batch3Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if is_write && ctx.actor == SCOPE_MOBILE_READONLY {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "readonly_forbidden",
            "Read-only mobile sessions cannot modify bot result checklists.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }

    let allowed_projects: Option<Vec<String>> =
        if let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) {
            let Some(verified) = ctx.b2.verify_cds_token(bearer) else {
                return Err(Box::new(json_error_opts(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Missing or invalid token",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            };
            if verified.scope == SCOPE_QA_NODE {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "This endpoint is not permitted for a qa:node session.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            if is_write && verified.scope == SCOPE_MOBILE_READONLY {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "readonly_forbidden",
                    "Read-only mobile sessions cannot modify bot result checklists.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            Some(verified.allowed_project_ids)
        } else {
            None
        };

    let b1 = ctx.as_batch1();
    let bid_lookup = bot_id.to_string();
    let bot_project_id = match run_db(ctx.db, move |db| {
        let bot = db.get_bot(&bid_lookup)?;
        Ok(bot
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string))
    })
    .await
    {
        Ok(pid) => pid,
        Err(err) => return Err(Box::new(db_error_response(err, &b1))),
    };

    if let Some(allowed) = allowed_projects
        && !allowed.is_empty()
        && let Some(ref pid) = bot_project_id
    {
        let scope = crate::approved_recall::RecallProjectScope::from_allowed(Some(allowed));
        let aliases =
            crate::features::read_api::registry::Registry::aliases(ctx.db).unwrap_or_default();
        if !scope.allows(Some(pid), &aliases) {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "project_forbidden",
                "This session is not permitted to access this bot's project.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    }

    Ok(())
}

pub async fn handle_bot_result_checklist_route(
    bot_id: String,
    tail: &str,
    method: &Method,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let matched = match_route(tail, ctx)?;
    let route = match matched {
        Ok(route) => route,
        Err(resp) => return Some(*resp),
    };
    let b1 = ctx.as_batch1();

    match route {
        ChecklistRoute::GetBlock { block_id } => {
            if !matches!(*method, Method::GET | Method::HEAD) {
                return Some(json_error_opts(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "Checklist block endpoint only supports GET.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Err(resp) = enforce_bot_checklist_access(&bot_id, false, ctx).await {
                return Some(*resp);
            }
            let bid = bot_id;
            let res = run_db(ctx.db, move |db| {
                db.get_bot_result_checklist(&bid, &block_id)
            })
            .await;
            Some(match res {
                Ok(payload) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            })
        }
        ChecklistRoute::PatchItem { block_id, item_id } => {
            if *method != Method::PATCH {
                return Some(json_error_opts(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "Checklist item endpoint only supports PATCH.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Err(resp) = enforce_bot_checklist_access(&bot_id, true, ctx).await {
                return Some(*resp);
            }
            let raw_body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let parsed: PatchChecklistItemBody = match serde_json::from_value(raw_body) {
                Ok(body) => body,
                Err(_) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        ERR_INVALID_CHECKLIST_INPUT,
                        "Expected JSON body {\"checked\": boolean, \"conversationId\"?: string}.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let bid = bot_id;
            let actor = ctx.actor.to_string();
            let res = run_db(ctx.db, move |db| {
                db.upsert_bot_result_checklist_item(UpsertBotResultChecklistItemInput {
                    bot_id: &bid,
                    block_id: &block_id,
                    item_id: &item_id,
                    checked: parsed.checked,
                    conversation_id: parsed.conversation_id.as_deref(),
                    actor: &actor,
                })
            })
            .await;
            Some(match res {
                Ok(payload) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            })
        }
    }
}
