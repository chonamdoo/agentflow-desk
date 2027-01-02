use std::collections::{HashMap, HashSet};

use af_desk_db::DbError;
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use super::Batch3Context;
use super::work_tasks::no_session;
use crate::account_failover::lookup_account_label;
use crate::batch1_context::db_error_response;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{is_owner_approval_actor, parse_query_map, run_db};
use crate::mobile_project_scope::session_in_scope;
use crate::orchestration::pm_work::READ_BOARD_MAX_AGE;
use crate::orchestration::session_agents::{
    AccountView, AgentScope, CursorError, load_session_agents,
};
use crate::routes_wave0::json_response_opts;

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 100;

type Reply = Response<Full<Bytes>>;

struct ListQuery {
    scope: AgentScope,
    limit: usize,
    cursor: Option<String>,
}

impl ListQuery {
    fn parse(raw: Option<&str>) -> Result<Self, &'static str> {
        let query = parse_query_map(raw);
        let scope = match query.get("scope") {
            Some(raw) => AgentScope::parse(raw).ok_or("scope must be active or past")?,
            None => AgentScope::Active,
        };
        let limit = match query.get("limit") {
            Some(raw) => raw
                .parse()
                .ok()
                .filter(|limit| (1..=MAX_LIMIT).contains(limit))
                .ok_or("limit must be 1 to 100")?,
            None => DEFAULT_LIMIT,
        };
        Ok(Self {
            scope,
            limit,
            cursor: query.get("cursor").cloned(),
        })
    }
}

async fn is_visible(ctx: &Batch3Context<'_>, session_id: &str) -> Result<bool, Box<Reply>> {
    let scope = super::recall_scope_for_request(ctx)
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))?;
    let id = session_id.to_string();
    run_db(ctx.db, move |db| {
        session_in_scope(db, &Registry::aliases(db)?, &scope, &id)
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1())))
}

async fn account_labels(
    ctx: &Batch3Context<'_>,
    session_ids: HashSet<String>,
) -> Result<HashMap<String, String>, DbError> {
    if session_ids.is_empty() {
        return Ok(HashMap::new());
    }
    run_db(ctx.db, move |db| {
        let accounts = db.list_provider_accounts()?;
        let mut labels = HashMap::new();
        for id in session_ids {
            let account_id = match db.get_session(&id) {
                Ok(session) => session.account_id,
                Err(DbError::NotFound { .. }) => continue,
                Err(err) => return Err(err),
            };
            if let Some(label) = lookup_account_label(&accounts, account_id.as_deref()) {
                labels.insert(id, label);
            }
        }
        Ok(labels)
    })
    .await
}

pub(super) async fn list(session_id: &str, ctx: &Batch3Context<'_>) -> Reply {
    match is_visible(ctx, session_id).await {
        Ok(true) => {}
        Ok(false) => return no_session(ctx, session_id),
        Err(reply) => return *reply,
    }
    let query = match ListQuery::parse(ctx.raw_query) {
        Ok(query) => query,
        Err(message) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", message),
    };
    let loaded = load_session_agents(
        ctx.state.work_tasks(),
        ctx.db,
        ctx.data_dir,
        session_id,
        ctx.host_state.current_mode() != HostMode::Normal,
        READ_BOARD_MAX_AGE,
    )
    .await;
    let agents = match loaded {
        Ok(agents) => agents,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let page = match agents.page(query.scope, query.cursor.as_deref(), query.limit) {
        Ok(page) => page,
        Err(CursorError::Invalid) => {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_cursor", "Invalid cursor");
        }
        Err(CursorError::Stale) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "agents_cursor_stale",
                "The agent list changed. Read it again from the first page",
            );
        }
    };
    let accounts = if is_owner_approval_actor(ctx.actor) {
        match account_labels(ctx, page.session_ids()).await {
            Ok(labels) => AccountView::Owner(labels),
            Err(err) => return db_error_response(err, &ctx.as_batch1()),
        }
    } else {
        AccountView::Hidden
    };
    json_response_opts(
        StatusCode::OK,
        &page.to_json(&accounts),
        ctx.csp_host,
        ctx.skip_csp,
    )
}
