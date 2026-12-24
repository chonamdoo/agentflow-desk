use super::{ReadError, calendar, gmail, identifier, imap, slack};
use crate::batch1_context::db_error_response;
use crate::http_primitives::run_db;
use crate::{auth::IngressMode, routes_batch3::Batch3Context, routes_wave0::json_response_opts};
use af_desk_db::{
    DbError,
    personal_connections::{
        ReadContext, ReadPrincipal,
        chat::{DEVICE, Operation},
    },
};
use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::{Value, json};

type Reply = Response<Full<Bytes>>;
pub(crate) const GRANT: &str = "/api/personal-connections/chat-permission";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Permission {
    bot_id: String,
    connector_id: String,
    conversation_id: String,
    operation: String,
    allow: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Message {
    conversation_id: String,
    content: String,
    personal_read: Request,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    connector_id: Option<String>,
    operation: String,
    request_id: String,
    args: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detail {
    search: Value,
    target: Target,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    sender: String,
    subject: String,
    received_at: chrono::DateTime<chrono::Utc>,
}

fn owner(ctx: &Batch3Context<'_>) -> bool {
    matches!(ctx.ingress_mode, IngressMode::Local)
        && crate::personal_access::is_install_owner(&ctx.as_batch2())
}

fn failure(ctx: &Batch3Context<'_>, e: ReadError) -> Reply {
    let (status, code, message) = match e {
        ReadError::Disabled => {
            return crate::capability::unavailable_response_with_message(
                crate::capability::Capability::PersonalConnectorRead,
                crate::capability::Reason::Disabled,
                "Allow this read for the private conversation.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        ReadError::Invalid => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_personal_chat",
            "Check the account, private conversation and query.",
        ),
        ReadError::Denied => (
            StatusCode::FORBIDDEN,
            "personal_read_denied",
            "Use the local owner and allow this operation.",
        ),
        ReadError::Changed => (
            StatusCode::CONFLICT,
            "permission_changed",
            "Check the current account and conversation, then ask again.",
        ),
        ReadError::Reauthenticate => (
            StatusCode::CONFLICT,
            "reauth_required",
            "Reconnect this account.",
        ),
        ReadError::NotFound => (
            StatusCode::NOT_FOUND,
            "personal_connection_not_found",
            "Choose an active account.",
        ),
        ReadError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            "Source unavailable. Retry later.",
        ),
    };
    ctx.err(status, code, message)
}

pub(crate) async fn permission(ctx: &Batch3Context<'_>) -> Reply {
    if !owner(ctx) {
        return failure(ctx, ReadError::Denied);
    }
    let Ok(p) = serde_json::from_slice::<Permission>(ctx.body) else {
        return failure(ctx, ReadError::Invalid);
    };
    if ctx.raw_query.is_some()
        || !matches!(
            p.operation.as_str(),
            "mail.list" | "mail.read" | calendar::OP | slack::OP
        )
        || !identifier(&p.connector_id)
        || !identifier(&p.bot_id)
        || !identifier(&p.conversation_id)
    {
        return failure(ctx, ReadError::Invalid);
    }
    let result = run_db(ctx.db, move |db| {
        let (owner, _) = db.personal_install_owner(false)?.ok_or(DbError::NotFound {
            code: "personal_connection_not_found",
            message: "Choose an active account.".into(),
        })?;
        let who = ReadPrincipal {
            owner,
            device: DEVICE.into(),
            bot: p.bot_id,
            context: ReadContext::Direct(p.conversation_id),
        };
        db.set_personal_read_permission(&p.connector_id, &who, &p.operation, p.allow)
    })
    .await;
    match result {
        Ok(()) => json_response_opts(
            StatusCode::OK,
            &json!({"allowed":p.allow}),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

async fn fetch(
    ctx: &Batch3Context<'_>,
    run: &gmail::Run<'_>,
    who: &ReadPrincipal,
    request: &Request,
    op: &str,
    args: Value,
) -> Result<Value, ReadError> {
    let data=json!({"connectorId":request.connector_id,"requestId":request.request_id,"operation":op,"args":args}).to_string();
    let read = Batch3Context {
        body: data.as_bytes(),
        ..*ctx
    };
    gmail::execute(run, &read, who, || owner(ctx), |page| page).await
}

async fn fetch_imap(
    ctx: &Batch3Context<'_>,
    run: &imap::Run<'_>,
    who: &ReadPrincipal,
    request: &Request,
    op: &str,
    args: Value,
) -> Result<Value, ReadError> {
    let data=json!({"connectorId":request.connector_id,"requestId":request.request_id,"operation":op,"args":args}).to_string();
    let read = Batch3Context {
        body: data.as_bytes(),
        ..*ctx
    };
    imap::execute(run, &read, who, || owner(ctx), |page| page).await
}

fn selection(page: &Value, target: Target) -> Option<Value> {
    if page["status"] != "ok" || page["missing"] != 0 || !page["nextCursor"].is_null() {
        return None;
    }
    let mut rows = page["items"].as_array()?.iter().filter(|row| {
        row["sender"] == target.sender
            && row["subject"] == target.subject
            && row["receivedAt"] == json!(target.received_at)
    });
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    Some(json!({"messageRef":row["messageRef"],"source":page["source"]}))
}

pub(crate) async fn interrupt(ctx: &Batch3Context<'_>) -> Result<(), DbError> {
    if owner(ctx)
        && let Some(server) = ctx.state.personal_workflow_server.clone()
    {
        run_db(ctx.db, move |db| db.interrupt_personal_chat(&server)).await?;
    }
    Ok(())
}

pub(crate) async fn execute(ctx: &Batch3Context<'_>, bot: String) -> Reply {
    if !owner(ctx) {
        return failure(ctx, ReadError::Denied);
    }
    let Some(server) = ctx.state.personal_workflow_server.clone() else {
        return failure(ctx, ReadError::Disabled);
    };
    let host = server.clone();
    let slot = match run_db(ctx.db, move |db| db.reserve_personal_chat(&host)).await {
        Ok(slot) => slot,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };
    let Ok(input) = serde_json::from_slice::<Message>(ctx.body) else {
        return failure(ctx, ReadError::Invalid);
    };
    let r = input.personal_read;
    let Some(id) = r.connector_id.clone() else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "account_selection_required",
            "Select the account for this question.",
        );
    };
    if ctx.raw_query.is_some()
        || ctx.body.len() > 8192
        || input.content.trim().is_empty()
        || !identifier(&input.conversation_id)
        || !identifier(&bot)
        || !identifier(&r.request_id)
        || !identifier(&id)
    {
        return failure(ctx, ReadError::Invalid);
    }
    let (search, target) = match r.operation.as_str() {
        "mail.list" | calendar::OP | slack::OP => (r.args.clone(), None),
        "mail.read" => {
            let Ok(d) = serde_json::from_value::<Detail>(r.args.clone()) else {
                return failure(ctx, ReadError::Invalid);
            };
            if d.target.sender.is_empty()
                || d.target.sender.len() > 320
                || d.target.subject.len() > 512
            {
                return failure(ctx, ReadError::Invalid);
            }
            (d.search, Some(d.target))
        }
        _ => return failure(ctx, ReadError::Invalid),
    };
    if !matches!(r.operation.as_str(), calendar::OP | slack::OP)
        && !gmail::valid_workflow_search(&search)
        && !imap::valid_chat_search(&search)
    {
        return failure(ctx, ReadError::Invalid);
    }
    let conversation = input.conversation_id.clone();
    let operation = match r.operation.as_str() {
        calendar::OP => Operation::Calendar,
        slack::OP => Operation::ChannelHistory,
        "mail.read" => Operation::Detail,
        _ => Operation::List,
    };
    let connection = id.clone();
    let started = run_db(ctx.db, move |db| {
        if !db.personal_connector_available(&server)? {
            return Ok(None);
        }
        db.begin_personal_chat(slot, &id, &bot, &conversation, operation)
            .map(Some)
    })
    .await;
    let who = match started {
        Ok(Some(who)) => who,
        Ok(None) => return failure(ctx, ReadError::Disabled),
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };
    let result = if operation == Operation::Calendar {
        match calendar::execute(ctx, &who, &connection, search).await {
            Ok(answer) => answer,
            Err(e) => return failure(ctx, e),
        }
    } else if operation == Operation::ChannelHistory {
        match slack::execute(ctx, &who, &connection, search).await {
            Ok(answer) => answer,
            Err(slack::SlackError::InsufficientScope {
                missing,
                remediation,
            }) => {
                return crate::routes_batch3::connectors_runtime::with_no_store(
                    json_response_opts(
                        StatusCode::FORBIDDEN,
                        &json!({
                            "error": {
                                "code": "insufficient_scope",
                                "message": remediation,
                                "missingPermissions": missing,
                                "remediation": remediation,
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                );
            }
            Err(slack::SlackError::RateLimited) => {
                return crate::routes_batch3::connectors_runtime::with_no_store(
                    json_response_opts(
                        StatusCode::SERVICE_UNAVAILABLE,
                        &json!({
                            "error": {
                                "code": "source_unavailable",
                                "reason": "rate_limited",
                                "message": "Slack rate limit reached. Wait before trying again.",
                                "remediation": "Slack rate limit reached. Wait before trying again.",
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                );
            }
            Err(slack::SlackError::Invalid) => return failure(ctx, ReadError::Invalid),
            Err(slack::SlackError::Denied) => return failure(ctx, ReadError::Denied),
            Err(slack::SlackError::Changed) => return failure(ctx, ReadError::Changed),
            Err(slack::SlackError::Reauthenticate) => {
                return failure(ctx, ReadError::Reauthenticate);
            }
            Err(slack::SlackError::Unavailable) => return failure(ctx, ReadError::Unavailable),
        }
    } else {
        let conn_owner = who.owner.clone();
        let conn_id = connection.clone();
        let kind = match run_db(ctx.db, move |db| {
            db.personal_connection_kind(&conn_owner, &conn_id)
        })
        .await
        {
            Ok(Some(k)) => k,
            Ok(None) => return failure(ctx, ReadError::NotFound),
            Err(_) => return failure(ctx, ReadError::Unavailable),
        };
        if kind == "imap_smtp" {
            let run = imap::Run::new(ctx.state);
            let page = match fetch_imap(ctx, &run, &who, &r, "mail.list", search).await {
                Ok(v) => v,
                Err(e) => return failure(ctx, e),
            };
            if let Some(target) = target {
                let Some(selected) = selection(&page, target) else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "mail_selection_required",
                        "Refresh the list and select one matching message.",
                    );
                };
                match fetch_imap(ctx, &run, &who, &r, "mail.read", selected).await {
                    Ok(v) => v,
                    Err(e) => return failure(ctx, e),
                }
            } else {
                page
            }
        } else {
            let run = gmail::Run::new(ctx.state);
            let page = match fetch(ctx, &run, &who, &r, "mail.list", search).await {
                Ok(v) => v,
                Err(e) => return failure(ctx, e),
            };
            if let Some(target) = target {
                let Some(selected) = selection(&page, target) else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "mail_selection_required",
                        "Refresh the list and select one matching message.",
                    );
                };
                match fetch(ctx, &run, &who, &r, "mail.read", selected).await {
                    Ok(v) => v,
                    Err(e) => return failure(ctx, e),
                }
            } else {
                page
            }
        }
    };
    let count = result["items"].as_array().map_or(0, Vec::len);
    let summary = if operation == Operation::Calendar {
        if result["status"] == "partial" {
            "기본 달력의 일정을 확인하지 못해 빈 시간을 확정할 수 없습니다.".to_owned()
        } else {
            format!("기본 달력에서 조건에 맞는 빈 시간 {count}개를 확인했습니다.")
        }
    } else if operation == Operation::ChannelHistory {
        if count == 0 && result["deletedCount"].as_u64().unwrap_or(0) > 0 {
            "허용된 Slack 채널의 조회 구간 메시지가 삭제되어 표시할 대화가 없습니다.".to_owned()
        } else if count == 0 {
            "허용된 Slack 채널에서 조건에 맞는 메시지가 없습니다.".to_owned()
        } else if !result["nextCursor"].is_null() {
            format!(
                "허용된 Slack 채널에서 봇 권한으로 메시지 {count}건을 확인했습니다. 다음 페이지가 있습니다."
            )
        } else {
            format!("허용된 Slack 채널에서 봇 권한으로 메시지 {count}건을 확인했습니다.")
        }
    } else if result["status"] == "partial" {
        format!("메일 {count}건을 확인했습니다. 일부 메일은 가져오지 못했습니다.")
    } else if !result["nextCursor"].is_null() {
        format!("메일 {count}건을 확인했습니다. 다음 페이지가 있습니다.")
    } else if operation == Operation::Detail {
        "다시 확인한 메일 한 건을 열었습니다.".to_owned()
    } else {
        format!("조건에 맞는 메일 {count}건을 확인했습니다.")
    };
    let answer = json!({"conversationId":input.conversation_id,"requestId":r.request_id,"summary":summary,"result":result});
    let csp = ctx.csp_host.map(str::to_owned);
    let skip = ctx.skip_csp;
    match run_db(ctx.db, move |db| {
        db.finish_personal_chat(&who, || {
            crate::routes_batch3::connectors_runtime::with_no_store(json_response_opts(
                StatusCode::OK,
                &answer,
                csp.as_deref(),
                skip,
            ))
        })
    })
    .await
    {
        Ok(response) => response,
        Err(
            DbError::Conflict { .. }
            | DbError::Forbidden { .. }
            | DbError::ForbiddenForBot { .. }
            | DbError::NotFound { .. }
            | DbError::Gone { .. },
        ) => failure(ctx, ReadError::Changed),
        Err(_) => failure(ctx, ReadError::Unavailable),
    }
}
