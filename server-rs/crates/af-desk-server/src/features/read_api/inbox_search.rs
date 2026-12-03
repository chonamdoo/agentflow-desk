use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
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
        let res = run_db(ctx.db, move |db| {
            db.list_inbox(status.as_deref(), project_id.as_deref(), limit)
        })
        .await;
        return Some(match res {
            Ok(list) => json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/inbox/counts" {
        let res = run_db(ctx.db, |db| db.inbox_counts()).await;
        return Some(match res {
            Ok(counts) => json_response_opts(StatusCode::OK, &counts, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(id) = path.strip_prefix("/inbox/") {
        if id.is_empty() || id.contains('/') {
            return None;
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
