use std::collections::HashMap;

use af_desk_db::DbError;
use af_protocol::host_mode::HostMode;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use super::Batch3Context;
use super::work_tasks::{may_see, no_session};
use crate::account_failover::lookup_account_label;
use crate::batch1_context::db_error_response;
use crate::http_primitives::{is_owner_approval_actor, parse_query_map, run_db};
use crate::orchestration::pm_work::READ_BOARD_MAX_AGE;
use crate::orchestration::session_agents::{
    AccountView, AgentScope, CursorError, SessionAgents, load_session_agents,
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

async fn account_labels(
    ctx: &Batch3Context<'_>,
    agents: &SessionAgents,
) -> Result<HashMap<String, String>, DbError> {
    let session_ids = agents.session_ids();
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
    match may_see(ctx, session_id).await {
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
    let labels = if is_owner_approval_actor(ctx.actor) {
        match account_labels(ctx, &agents).await {
            Ok(labels) => Some(labels),
            Err(err) => return db_error_response(err, &ctx.as_batch1()),
        }
    } else {
        None
    };
    let accounts = labels
        .as_ref()
        .map_or(AccountView::Hidden, AccountView::Owner);
    match agents.page_json(query.scope, query.cursor.as_deref(), query.limit, &accounts) {
        Ok(page) => json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp),
        Err(CursorError::Invalid) => {
            ctx.err(StatusCode::BAD_REQUEST, "invalid_cursor", "Invalid cursor")
        }
        Err(CursorError::Stale) => ctx.err(
            StatusCode::CONFLICT,
            "agents_cursor_stale",
            "The agent list changed. Read it again from the first page",
        ),
    }
}
