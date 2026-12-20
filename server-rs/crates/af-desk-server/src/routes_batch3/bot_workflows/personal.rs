use super::*;
use crate::{
    auth::IngressMode,
    personal_connections::{ReadError, gmail},
};
use af_desk_db::{
    bot_workflows::personal::device,
    personal_connections::{ReadContext, ReadPrincipal},
};
use serde::Deserialize;

type Reply = Response<Full<Bytes>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Permission {
    connector_id: String,
    bot_id: String,
    workflow_id: String,
    operation: String,
    allow: bool,
}

struct Plan<'a> {
    id: &'a str,
    args: &'a Value,
    field: &'a str,
    value: &'a str,
}

impl<'a> Plan<'a> {
    fn parse(def: &'a Value) -> Option<Self> {
        let [read, filter] = def["definition"]["steps"].as_array()?.as_slice() else {
            return None;
        };
        if def["enabled"] != true
            || def["trigger"]["type"] != "manual"
            || read["kind"] != "connector_read"
            || read["operation"] != "mail.list"
            || !gmail::valid_workflow_search(&read["args"])
            || filter["kind"] != "tabular_query"
            || filter["inputFormat"] != "json"
            || filter["sourceStateKey"] != read["outputKey"]
        {
            return None;
        }
        let (field, quoted) = filter["sql"]
            .as_str()?
            .strip_prefix("SELECT * FROM rows WHERE ")?
            .split_once(" = ")?;
        let value = quoted.strip_prefix('\'')?.strip_suffix('\'')?;
        if !matches!(field, "subject" | "sender")
            || value.contains('\'')
            || value.len() > 512
            || value.chars().any(char::is_control)
        {
            return None;
        }
        Some(Self {
            id: read["connectorId"].as_str()?,
            args: &read["args"],
            field,
            value,
        })
    }
    fn filter(&self, page: Value) -> Result<(usize, usize), ReadError> {
        let items = page["items"].as_array().ok_or(ReadError::Unavailable)?;
        if page["untrusted"] != true || page["missing"] != 0 || !page["nextCursor"].is_null() {
            return Err(ReadError::Unavailable);
        }
        Ok((
            items.len(),
            items
                .iter()
                .filter(|row| row[self.field] == self.value)
                .count(),
        ))
    }
}

fn owner(ctx: &Batch3Context<'_>) -> bool {
    matches!(ctx.ingress_mode, IngressMode::Local)
        && crate::personal_access::is_install_owner(&ctx.as_batch2())
}

fn unsupported(ctx: &Batch3Context<'_>) -> Reply {
    ctx.err(
        StatusCode::UNPROCESSABLE_ENTITY,
        "unsupported_personal_workflow",
        "Use a manual mail.list with inbox search arguments and a subject or sender equality filter.",
    )
}

fn failure(ctx: &Batch3Context<'_>, e: ReadError) -> Reply {
    let (status, code, message) = match e {
        ReadError::Disabled => {
            return crate::capability::unavailable_response_with_message(
                crate::capability::Capability::PersonalConnectorRead,
                crate::capability::Reason::Disabled,
                "Allow the connection, bot, workflow and mail.list first.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        ReadError::Invalid => return unsupported(ctx),
        ReadError::Denied => (
            StatusCode::FORBIDDEN,
            "personal_read_denied",
            "Use the local owner and allow this workflow.",
        ),
        ReadError::NotFound => (
            StatusCode::NOT_FOUND,
            "personal_connection_not_found",
            "Connect the account again.",
        ),
        ReadError::Changed => (
            StatusCode::CONFLICT,
            "permission_changed",
            "Check workflow permissions and start a new run.",
        ),
        ReadError::Reauthenticate => (
            StatusCode::CONFLICT,
            "reauth_required",
            "Reconnect the account before retrying.",
        ),
        ReadError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "source_unavailable",
            "Results incomplete. Narrow the search or retry in a new run.",
        ),
    };
    ctx.err(status, code, message)
}

pub(in crate::routes_batch3) async fn permission(ctx: &Batch3Context<'_>) -> Reply {
    if !owner(ctx) {
        return failure(ctx, ReadError::Denied);
    }
    let Ok(p) = serde_json::from_slice::<Permission>(ctx.body) else {
        return unsupported(ctx);
    };
    if ctx.raw_query.is_some() || p.operation != "mail.list" {
        return unsupported(ctx);
    }
    let device = if p.allow {
        let (bot, workflow) = (p.bot_id.clone(), p.workflow_id.clone());
        let def = match run_db(ctx.db, move |db| {
            db.get_bot_workflow_definition(&bot, &workflow)
        })
        .await
        {
            Ok(def) => def,
            Err(e) => return db_error_response(e, &ctx.as_batch1()),
        };
        if Plan::parse(&def).is_none_or(|plan| plan.id != p.connector_id) {
            return unsupported(ctx);
        }
        device(&def)
    } else {
        "local:".into()
    };
    let result = run_db(ctx.db, move |db| {
        let (owner, _) = db.personal_install_owner(false)?.ok_or(DbError::Poisoned)?;
        let who = ReadPrincipal {
            owner,
            device,
            bot: p.bot_id,
            context: ReadContext::Workflow(p.workflow_id),
        };
        db.set_personal_read_permission(&p.connector_id, &who, &p.operation, p.allow)?;
        Ok(json!({"allowed":p.allow}))
    })
    .await;
    reply(ctx, StatusCode::OK, false, result).await
}

pub(super) async fn execute(ctx: &Batch3Context<'_>, def: Value, body: Value) -> Reply {
    if !owner(ctx) {
        return failure(ctx, ReadError::Denied);
    }
    let boundaries = crate::personal_host::compute_boundaries(ctx);
    if !boundaries.features.connector_read.available {
        let code = boundaries
            .features
            .connector_read
            .reason_code
            .as_deref()
            .unwrap_or("source_unavailable");
        return ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            code,
            "Personal connector read blocked by host network boundary",
        );
    }
    let Some(plan) = Plan::parse(&def) else {
        return unsupported(ctx);
    };
    if ctx.raw_query.is_some()
        || !body.as_object().is_some_and(|m| {
            m.keys()
                .all(|k| matches!(k.as_str(), "workflowRunId" | "dryRun"))
        })
        || body.get("dryRun").is_some_and(|v| v != false)
        || body.get("workflowRunId").is_some_and(|v| !v.is_string())
    {
        return unsupported(ctx);
    }
    let Some(server) = ctx.state.personal_workflow_server.as_ref() else {
        return failure(ctx, ReadError::Disabled);
    };
    let server = server.clone();
    let bot = def["botId"].as_str().unwrap_or_default().to_owned();
    let workflow = def["workflowId"].as_str().unwrap_or_default().to_owned();
    let device = device(&def);
    let id = plan.id.to_owned();
    let started = run_db(ctx.db, move |db| {
        if !db.personal_workflow_available(&server)? {
            return Ok(None);
        }
        let who = ReadPrincipal {
            owner: db.oauth_owner(false)?.account,
            device,
            bot,
            context: ReadContext::Workflow(workflow),
        };
        db.begin_personal_workflow(&server, &id, who, body["workflowRunId"].as_str())
            .map(Some)
    })
    .await;
    let who = match started {
        Ok(Some(who)) => who,
        Ok(None) => return failure(ctx, ReadError::Disabled),
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };
    let data = json!({"operation":"mail.list","args":plan.args,"connectorId":plan.id,"requestId":uuid::Uuid::new_v4().to_string()}).to_string();
    let read = Batch3Context {
        body: data.as_bytes(),
        ..*ctx
    };
    let mut incomplete = None;
    let result = {
        let run = gmail::Run::new(ctx.state);
        gmail::execute(
            &run,
            &read,
            &who,
            || owner(ctx),
            |page| {
                if page["missing"].as_u64().is_some_and(|n| n > 0) {
                    incomplete = Some("missing_items");
                } else if !page["nextCursor"].is_null() {
                    incomplete = Some("more_pages");
                }
                plan.filter(page)
            },
        )
        .await
        .and_then(|v| v)
    };
    let id = plan.id.to_owned();
    let counts = result.as_ref().ok().copied();
    let saved = run_db(ctx.db, move |db| {
        let saved = db.finish_personal_workflow(&id, &who, counts);
        if counts.is_some() && saved.is_err() {
            let _ = db.finish_personal_workflow(&id, &who, None);
        }
        saved
    })
    .await;
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    match saved {
        Err(DbError::Conflict { .. } | DbError::Forbidden { .. } | DbError::NotFound { .. }) => {
            failure(ctx, ReadError::Changed)
        }
        Err(e) => db_error_response(e, &ctx.as_batch1()),
        Ok(v) => match result {
            Ok(_) => reply(ctx, StatusCode::CREATED, false, Ok(v)).await,
            Err(ReadError::Unavailable) if incomplete.is_some() => {
                crate::routes_batch3::connectors_runtime::with_no_store(
                    crate::routes_wave0::json_response_opts(
                        StatusCode::SERVICE_UNAVAILABLE,
                        &json!({"error":{"code":"source_unavailable","reason":incomplete,"message":"Narrow the search and start a new run."}}),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                )
            }
            Err(e) => failure(ctx, e),
        },
    }
}
