use af_desk_db::personal_connections::actions::{
    PersonalActionActor, PersonalActionActorKind, PersonalActionKind,
};
use af_desk_db::personal_connections::reply_drafts::{
    CreatePersonalReplyDraftInput, EditPersonalReplyDraftInput, RequestReplyDraftSendInput,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use super::actions::{action_db_error_response, install_owner, resolve_action_actor};
use super::identifier;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::connectors_runtime::{self as rt, with_no_store};
use crate::routes_wave0::json_response_opts;

const DRAFTS_ROOT: &str = "/api/personal-connections/reply-drafts";

pub(crate) enum ReplyDraftRoute<'a> {
    List,
    Create,
    Get(&'a str),
    Edit(&'a str),
    Cancel(&'a str),
    RequestSend(&'a str),
}

pub(crate) fn parse_route<'a>(method: &Method, path: &'a str) -> Option<ReplyDraftRoute<'a>> {
    if path == DRAFTS_ROOT {
        return match *method {
            Method::GET => Some(ReplyDraftRoute::List),
            Method::POST => Some(ReplyDraftRoute::Create),
            _ => None,
        };
    }
    let rest = path.strip_prefix("/api/personal-connections/reply-drafts/")?;
    if let Some((id, sub)) = rest.split_once('/') {
        if !identifier(id) || sub.contains('/') {
            return None;
        }
        return match (method, sub) {
            (&Method::POST, "cancel") => Some(ReplyDraftRoute::Cancel(id)),
            (&Method::POST, "request-send") => Some(ReplyDraftRoute::RequestSend(id)),
            _ => None,
        };
    }
    if !identifier(rest) {
        return None;
    }
    match *method {
        Method::GET => Some(ReplyDraftRoute::Get(rest)),
        Method::PUT => Some(ReplyDraftRoute::Edit(rest)),
        Method::DELETE => Some(ReplyDraftRoute::Cancel(rest)),
        _ => None,
    }
}

pub(crate) fn matches_known_path(method: &Method, path: &str) -> bool {
    parse_route(method, path).is_some()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateDraftBody {
    connection_id: String,
    bot_id: String,
    conversation_id: String,
    action_kind: String,
    payload: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EditDraftBody {
    #[serde(default)]
    connection_id: Option<String>,
    payload: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RequestSendBody {
    device_scope: String,
    #[serde(default)]
    ttl_ms: Option<i64>,
    #[serde(default)]
    confirm_repeat: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatDraftMessage {
    conversation_id: String,
    content: String,
    personal_reply_draft: ChatDraftOp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatDraftOp {
    op: String,
    #[serde(default)]
    draft_id: Option<String>,
    #[serde(default)]
    connection_id: Option<String>,
    #[serde(default)]
    action_kind: Option<String>,
    #[serde(default)]
    payload: Option<Value>,
    #[serde(default)]
    device_scope: Option<String>,
    #[serde(default)]
    ttl_ms: Option<i64>,
    #[serde(default)]
    confirm_repeat: bool,
}

fn require_host_owner(
    ctx: &Batch3Context<'_>,
) -> Result<PersonalActionActor, Box<Response<Full<Bytes>>>> {
    let actor = resolve_action_actor(ctx)?;
    if !matches!(
        actor.kind,
        PersonalActionActorKind::LocalOwner | PersonalActionActorKind::AttachOwner
    ) {
        return Err(Box::new(with_no_store(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only owner host session can manage personal reply drafts",
        ))));
    }
    Ok(actor)
}

fn parse_reply_kind(raw: &str) -> Option<PersonalActionKind> {
    match PersonalActionKind::parse(raw) {
        Some(PersonalActionKind::MailSend) => Some(PersonalActionKind::MailSend),
        Some(PersonalActionKind::ChannelSend) => Some(PersonalActionKind::ChannelSend),
        _ => None,
    }
}

pub(crate) async fn handle_route(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let Some(route) = parse_route(method, path) else {
        return with_no_store(ctx.err(StatusCode::NOT_FOUND, "not_found", "Not found"));
    };
    let cap_open = match ctx.state.personal_workflow_server.clone() {
        Some(server) => run_db(ctx.db, move |db| db.personal_reply_draft_available(&server))
            .await
            .unwrap_or(false),
        None => false,
    };
    if !cap_open {
        return with_no_store(crate::capability::unavailable_response(
            crate::capability::Capability::PersonalConnectorRead,
            crate::capability::Reason::Disabled,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if ctx.raw_query.is_some() {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Query parameters are not allowed",
        ));
    }
    let actor = match require_host_owner(ctx) {
        Ok(a) => a,
        Err(resp) => return *resp,
    };
    let resp = match route {
        ReplyDraftRoute::List => handle_list(ctx).await,
        ReplyDraftRoute::Create => handle_create(ctx).await,
        ReplyDraftRoute::Get(id) => handle_get(ctx, id.to_string()).await,
        ReplyDraftRoute::Edit(id) => handle_edit(ctx, actor, id.to_string()).await,
        ReplyDraftRoute::Cancel(id) => handle_cancel(ctx, actor, id.to_string()).await,
        ReplyDraftRoute::RequestSend(id) => handle_request_send(ctx, actor, id.to_string()).await,
    };
    with_no_store(resp)
}

async fn handle_list(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.list_personal_reply_drafts(&owner)
    })
    .await;
    match res {
        Ok(drafts) => json_response_opts(
            StatusCode::OK,
            &json!({ "drafts": drafts }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_get(ctx: &Batch3Context<'_>, draft_id: String) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.get_personal_reply_draft(&owner, &draft_id)
    })
    .await;
    match res {
        Ok(draft) => json_response_opts(
            StatusCode::OK,
            &json!({ "draft": draft }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_create(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let Ok(body) = serde_json::from_slice::<CreateDraftBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid reply draft payload",
        );
    };
    let Some(action_kind) = parse_reply_kind(&body.action_kind) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_action_kind",
            "Reply drafts only support mail.send and channel.send",
        );
    };
    if !identifier(&body.connection_id)
        || !identifier(&body.bot_id)
        || !identifier(&body.conversation_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid identifier",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.create_personal_reply_draft(CreatePersonalReplyDraftInput {
            owner,
            bot_id: body.bot_id,
            conversation_id: body.conversation_id,
            connection_id: body.connection_id,
            action_kind,
            raw_payload: body.payload,
        })
    })
    .await;
    match res {
        Ok(draft) => json_response_opts(
            StatusCode::CREATED,
            &json!({ "draft": draft }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_edit(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    draft_id: String,
) -> Response<Full<Bytes>> {
    let Ok(body) = serde_json::from_slice::<EditDraftBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid reply draft edit payload",
        );
    };
    if let Some(ref conn_id) = body.connection_id
        && !identifier(conn_id)
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid connectionId",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.edit_personal_reply_draft(EditPersonalReplyDraftInput {
            owner,
            actor,
            draft_id,
            connection_id: body.connection_id,
            raw_payload: body.payload,
        })
    })
    .await;
    match res {
        Ok(draft) => json_response_opts(
            StatusCode::OK,
            &json!({ "draft": draft }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_cancel(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    draft_id: String,
) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() && ctx.body != b"{}" {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Unexpected body",
        );
    }
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.cancel_personal_reply_draft(&owner, &actor, &draft_id)
    })
    .await;
    match res {
        Ok(draft) => json_response_opts(
            StatusCode::OK,
            &json!({ "cancelled": true, "draft": draft }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

async fn handle_request_send(
    ctx: &Batch3Context<'_>,
    actor: PersonalActionActor,
    draft_id: String,
) -> Response<Full<Bytes>> {
    if let Err(resp) = rt::require_connector_gate_open(ctx).await {
        return *resp;
    }
    let Ok(body) = serde_json::from_slice::<RequestSendBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "deviceScope is required to request send approval",
        );
    };
    let res = run_db(ctx.db, move |db| {
        let owner = install_owner(db)?;
        db.request_personal_reply_draft_send(RequestReplyDraftSendInput {
            owner,
            actor,
            draft_id,
            device_scope: body.device_scope,
            ttl_ms: body.ttl_ms,
            confirm_repeat: body.confirm_repeat,
        })
    })
    .await;
    match res {
        Ok((draft, action)) => json_response_opts(
            StatusCode::OK,
            &json!({ "draft": draft, "action": action }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => action_db_error_response(err, ctx),
    }
}

pub(crate) async fn handle_chat_message(
    ctx: &Batch3Context<'_>,
    bot_id: String,
) -> Response<Full<Bytes>> {
    let cap_open = match ctx.state.personal_workflow_server.clone() {
        Some(server) => run_db(ctx.db, move |db| db.personal_reply_draft_available(&server))
            .await
            .unwrap_or(false),
        None => false,
    };
    if !cap_open {
        return with_no_store(crate::capability::unavailable_response(
            crate::capability::Capability::PersonalConnectorRead,
            crate::capability::Reason::Disabled,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let actor = match require_host_owner(ctx) {
        Ok(a) => a,
        Err(resp) => return *resp,
    };
    if ctx.raw_query.is_some() || ctx.body.len() > 65_536 {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid personal reply draft chat request",
        ));
    }
    let Ok(msg) = serde_json::from_slice::<ChatDraftMessage>(ctx.body) else {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid personalReplyDraft message payload",
        ));
    };
    if msg.content.trim().is_empty() || !identifier(&msg.conversation_id) || !identifier(&bot_id) {
        return with_no_store(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid conversationId, botId, or content",
        ));
    }
    let op = msg.personal_reply_draft;
    let conv_id = msg.conversation_id;
    let resp = match op.op.as_str() {
        "create" => {
            let Some(conn_id) = op.connection_id.filter(|s| identifier(s)) else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "connectionId is required",
                ));
            };
            let Some(action_kind) = op.action_kind.as_deref().and_then(parse_reply_kind) else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_action_kind",
                    "Reply drafts only support mail.send and channel.send",
                ));
            };
            let Some(payload) = op.payload else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "payload is required",
                ));
            };
            let cid_out = conv_id.clone();
            match run_db(ctx.db, move |db| {
                let owner = install_owner(db)?;
                db.create_personal_reply_draft(CreatePersonalReplyDraftInput {
                    owner,
                    bot_id,
                    conversation_id: conv_id,
                    connection_id: conn_id,
                    action_kind,
                    raw_payload: payload,
                })
            })
            .await
            {
                Ok(draft) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "conversationId": cid_out,
                        "summary": "로컬 답장 초안을 저장했습니다. 실제 발송 전 검토와 승인이 필요합니다.",
                        "draft": draft,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => action_db_error_response(err, ctx),
            }
        }
        "edit" => {
            let Some(draft_id) = op.draft_id.filter(|s| identifier(s)) else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "draftId is required",
                ));
            };
            if let Some(ref conn_id) = op.connection_id
                && !identifier(conn_id)
            {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "Invalid connectionId",
                ));
            }
            let Some(payload) = op.payload else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "payload is required",
                ));
            };
            let cid_out = conv_id.clone();
            match run_db(ctx.db, move |db| {
                let owner = install_owner(db)?;
                let existing = db.get_personal_reply_draft(&owner, &draft_id)?;
                if existing.bot_id != bot_id || existing.conversation_id != conv_id {
                    return Err(af_desk_db::DbError::Forbidden {
                        code: "draft_conversation_mismatch",
                        message: "Reply draft does not belong to this conversation".into(),
                    });
                }
                db.edit_personal_reply_draft(EditPersonalReplyDraftInput {
                    owner,
                    actor,
                    draft_id,
                    connection_id: op.connection_id,
                    raw_payload: payload,
                })
            })
            .await
            {
                Ok(draft) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "conversationId": cid_out,
                        "summary": "로컬 답장 초안을 수정했습니다. 기존 발송 승인은 무효화되었습니다.",
                        "draft": draft,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => action_db_error_response(err, ctx),
            }
        }
        "cancel" => {
            let Some(draft_id) = op.draft_id.filter(|s| identifier(s)) else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "draftId is required",
                ));
            };
            let cid_out = conv_id.clone();
            match run_db(ctx.db, move |db| {
                let owner = install_owner(db)?;
                let existing = db.get_personal_reply_draft(&owner, &draft_id)?;
                if existing.bot_id != bot_id || existing.conversation_id != conv_id {
                    return Err(af_desk_db::DbError::Forbidden {
                        code: "draft_conversation_mismatch",
                        message: "Reply draft does not belong to this conversation".into(),
                    });
                }
                db.cancel_personal_reply_draft(&owner, &actor, &draft_id)
            })
            .await
            {
                Ok(draft) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "conversationId": cid_out,
                        "summary": "답장 초안을 취소했습니다.",
                        "cancelled": true,
                        "draft": draft,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => action_db_error_response(err, ctx),
            }
        }
        "request_send" => {
            if let Err(resp) = rt::require_connector_gate_open(ctx).await {
                return with_no_store(*resp);
            }
            let Some(draft_id) = op.draft_id.filter(|s| identifier(s)) else {
                return with_no_store(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invalid_input",
                    "draftId is required",
                ));
            };
            let device_scope = op.device_scope.unwrap_or_else(|| "local_only".to_string());
            let cid_out = conv_id.clone();
            match run_db(ctx.db, move |db| {
                let owner = install_owner(db)?;
                let existing = db.get_personal_reply_draft(&owner, &draft_id)?;
                if existing.bot_id != bot_id || existing.conversation_id != conv_id {
                    return Err(af_desk_db::DbError::Forbidden {
                        code: "draft_conversation_mismatch",
                        message: "Reply draft does not belong to this conversation".into(),
                    });
                }
                db.request_personal_reply_draft_send(RequestReplyDraftSendInput {
                    owner,
                    actor,
                    draft_id,
                    device_scope,
                    ttl_ms: op.ttl_ms,
                    confirm_repeat: op.confirm_repeat,
                })
            })
            .await
            {
                Ok((draft, action)) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "conversationId": cid_out,
                        "summary": "발송 승인 요청을 생성했습니다. 승인 후 1회만 발송됩니다.",
                        "draft": draft,
                        "action": action,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => action_db_error_response(err, ctx),
            }
        }
        _ => ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "personalReplyDraft.op must be create, edit, cancel, or request_send",
        ),
    };
    with_no_store(resp)
}
