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
        ReadError::Disabled => (
            StatusCode::SERVICE_UNAVAILABLE,
            "capability_unavailable",
            "Allow the connection, bot, workflow and mail.list first.",
        ),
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
        let def = match ctx
            .db
            .get_bot_workflow_definition(&p.bot_id, &p.workflow_id)
        {
            Ok(def) => def,
            Err(e) => return db_error_response(e, &ctx.as_batch1()),
        };
        if !Plan::parse(&def).is_some_and(|plan| plan.id == p.connector_id) {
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
    if !ctx.db.personal_workflow_available(server).unwrap_or(false) {
        return failure(ctx, ReadError::Disabled);
    }
    let Ok(owner_id) = ctx.db.oauth_owner(false) else {
        return failure(ctx, ReadError::Denied);
    };
    let who = ReadPrincipal {
        owner: owner_id.account,
        device: device(&def),
        bot: def["botId"].as_str().unwrap_or_default().into(),
        context: ReadContext::Workflow(def["workflowId"].as_str().unwrap_or_default().into()),
    };
    let who =
        match ctx
            .db
            .begin_personal_workflow(server, plan.id, who, body["workflowRunId"].as_str())
        {
            Ok(w) => w,
            Err(e) => return db_error_response(e, &ctx.as_batch1()),
        };
    let data = json!({"operation":"mail.list","args":plan.args,"connectorId":plan.id,"requestId":uuid::Uuid::new_v4().to_string()}).to_string();
    let read = Batch3Context {
        body: data.as_bytes(),
        ..*ctx
    };
    let result = {
        let run = gmail::Run::new(ctx.state);
        gmail::execute(&run, &read, &who, || owner(ctx), |page| plan.filter(page))
            .await
            .and_then(|v| v)
    };
    let counts = match result {
        Ok(counts) => counts,
        Err(e) => {
            if ctx
                .db
                .finish_personal_workflow(plan.id, &who, None)
                .is_err()
            {
                return failure(ctx, ReadError::Changed);
            }
            return failure(ctx, e);
        }
    };
    match ctx.db.finish_personal_workflow(plan.id, &who, Some(counts)) {
        Ok(v) => reply(ctx, StatusCode::CREATED, true, Ok(v)).await,
        Err(_) => {
            let _ = ctx.db.finish_personal_workflow(plan.id, &who, None);
            failure(ctx, ReadError::Changed)
        }
    }
}
