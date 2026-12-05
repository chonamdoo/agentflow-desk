use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use crate::auth::try_decode_uri_component;
use crate::routes_batch1::{
    AF_INBOX_ID_PREFIX, Batch1Context, db_error_response, parse_query_map, run_db,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/inbox" {
        let q = parse_query_map(ctx.raw_query);
        let status = q.get("status").cloned();
        let project_id = q.get("projectId").cloned();
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(200);
        let computed = match (&ctx.af_attach, status.as_deref()) {
            (Some(view), None | Some("open")) => view.computed_inbox(project_id.as_deref()),
            _ => Vec::new(),
        };
        let res = run_db(ctx.db, move |db| {
            db.list_inbox(status.as_deref(), project_id.as_deref(), limit)
        })
        .await;
        return Some(match res {
            Ok(mut list) => {
                list.extend(computed);
                json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/inbox/counts" {
        let computed = ctx
            .af_attach
            .as_ref()
            .map(|view| view.computed_inbox(None))
            .unwrap_or_default();
        let res = run_db(ctx.db, |db| db.inbox_counts()).await;
        return Some(match res {
            Ok(mut counts) => {
                let added = i64::try_from(computed.len()).unwrap_or(i64::MAX);
                let needs_you = computed
                    .iter()
                    .filter(|item| item.notify == "needs_you")
                    .count();
                counts.open = counts.open.saturating_add(added);
                counts.total = counts.total.saturating_add(added);
                counts.needs_you = counts
                    .needs_you
                    .saturating_add(i64::try_from(needs_you).unwrap_or(i64::MAX));
                json_response_opts(StatusCode::OK, &counts, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(id) = path.strip_prefix("/inbox/") {
        if id.is_empty() || id.contains('/') {
            return None;
        }
        let id = try_decode_uri_component(id);
        let id = id.as_str();
        if id.starts_with(AF_INBOX_ID_PREFIX) {
            let found = ctx.af_attach.as_ref().and_then(|view| {
                view.computed_inbox(None)
                    .into_iter()
                    .find(|item| item.id == id)
            });
            return Some(match found {
                Some(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
                None => json_error_opts(
                    StatusCode::NOT_FOUND,
                    "inbox_item_not_found",
                    &format!("Inbox item {id} not found"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            });
        }
        let item_id = id.to_string();
        let res = run_db(ctx.db, move |db| db.get_inbox_item(&item_id)).await;
        return Some(match res {
            Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/search/transcripts" {
        let q = parse_query_map(ctx.raw_query);
        let Some(query_text) = q.get("q").filter(|s| !s.trim().is_empty()).cloned() else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Missing query parameter q",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let project_id = q.get("projectId").cloned();
        let session_id = q.get("sessionId").cloned();
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(50);
        let cursor = q.get("cursor").and_then(|v| v.parse::<i64>().ok());
        let res = run_db(ctx.db, move |db| {
            db.search_transcripts(
                &query_text,
                project_id.as_deref(),
                session_id.as_deref(),
                limit,
                cursor,
            )
        })
        .await;
        return Some(match res {
            Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
}
