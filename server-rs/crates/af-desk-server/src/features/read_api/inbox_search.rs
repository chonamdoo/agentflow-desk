use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use super::registry::Registry;
use crate::auth::try_decode_uri_component;
use crate::routes_batch1::{
    AF_INBOX_ID_PREFIX, Batch1Context, db_error_response, parse_query_map, run_db,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/inbox" {
        let scope = match &ctx.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        let q = parse_query_map(ctx.raw_query);
        let status = q.get("status").cloned();
        let session_id = q.get("sessionId").cloned();
        let project_id = q.get("projectId").cloned();
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(200);
        let computed = match (&ctx.af_attach, status.as_deref(), &session_id) {
            (Some(view), None | Some("open"), None) => view.computed_inbox(project_id.as_deref()),
            _ => Vec::new(),
        };
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            let mut computed = computed;
            if scope.is_restricted() {
                computed.retain(|item| scope.allows(item.project_id.as_deref(), &registry));
            }
            if let Some(req_pid) = project_id.as_deref()
                && scope.is_restricted()
                && !scope.allows(Some(req_pid), &registry)
            {
                return Ok(Vec::new());
            }
            let db_project_filter = if scope.is_restricted() {
                None
            } else {
                project_id.clone().map(|mut id| {
                    registry.storage_id(&mut id);
                    id
                })
            };
            let fetch_limit = if scope.is_restricted() {
                usize::MAX
            } else {
                limit
            };
            let mut items = db.list_inbox_for_session(
                status.as_deref(),
                db_project_filter.as_deref(),
                session_id.as_deref(),
                fetch_limit,
            )?;
            if scope.is_restricted() {
                items.retain(|item| {
                    let in_scope = scope.allows(item.project_id.as_deref(), &registry);
                    let matches_requested = project_id.as_deref().is_none_or(|req_pid| {
                        item.project_id.as_deref().is_some_and(|item_pid| {
                            crate::approved_recall::RecallProjectScope::same_project_id(
                                req_pid, item_pid, &registry,
                            )
                        })
                    });
                    in_scope && matches_requested
                });
                items.truncate(limit);
            }
            for item in &mut items {
                if let Some(id) = &mut item.project_id {
                    registry.public_id(id);
                }
            }
            items.extend(computed);
            Ok(items)
        })
        .await;
        return Some(match res {
            Ok(list) => json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/inbox/counts" {
        let scope = match &ctx.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        let computed = ctx
            .af_attach
            .as_ref()
            .map(|view| view.computed_inbox(None))
            .unwrap_or_default();
        let res = run_db(ctx.db, move |db| {
            let mut computed = computed;
            let mut counts = if scope.is_restricted() {
                let registry = Registry::aliases(db)?;
                computed.retain(|item| scope.allows(item.project_id.as_deref(), &registry));
                let all = db.list_inbox_for_session(None, None, None, usize::MAX)?;
                let mut open = 0i64;
                let mut needs_you = 0i64;
                let mut total = 0i64;
                for item in all {
                    if !scope.allows(item.project_id.as_deref(), &registry) {
                        continue;
                    }
                    total = total.saturating_add(1);
                    if item.status == "open" {
                        open = open.saturating_add(1);
                        if item.notify == "needs_you" {
                            needs_you = needs_you.saturating_add(1);
                        }
                    }
                }
                af_desk_db::InboxCounts {
                    open,
                    needs_you,
                    total,
                }
            } else {
                db.inbox_counts()?
            };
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
            Ok(counts)
        })
        .await;
        return Some(match res {
            Ok(counts) => json_response_opts(StatusCode::OK, &counts, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(id) = path.strip_prefix("/inbox/") {
        if id.is_empty() || id.contains('/') {
            return None;
        }
        let scope = match &ctx.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        let id = try_decode_uri_component(id);
        let id = id.as_str();
        if id.starts_with(AF_INBOX_ID_PREFIX) {
            let found = ctx.af_attach.as_ref().and_then(|view| {
                view.computed_inbox(None)
                    .into_iter()
                    .find(|item| item.id == id)
            });
            let found = match found {
                Some(item) if scope.is_restricted() => {
                    let item_pid = item.project_id.clone();
                    let allowed = run_db(ctx.db, move |db| {
                        let aliases = Registry::aliases(db)?;
                        Ok(scope.allows(item_pid.as_deref(), &aliases))
                    })
                    .await
                    .unwrap_or(false);
                    allowed.then_some(item)
                }
                other => other,
            };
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
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let mut item = db.get_inbox_item(&item_id)?;
            if scope.is_restricted() && !scope.allows(item.project_id.as_deref(), &aliases) {
                return Err(af_desk_db::DbError::NotFound {
                    code: "inbox_item_not_found",
                    message: format!("Inbox item {item_id} not found"),
                });
            }
            if let Some(id) = &mut item.project_id {
                aliases.public_id(id);
            }
            Ok(item)
        })
        .await;
        return Some(match res {
            Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/search/transcripts" {
        let bad_request = |message| {
            Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                message,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        };
        let mut q = std::collections::BTreeMap::new();
        for (key, value) in
            url::form_urlencoded::parse(ctx.raw_query.unwrap_or_default().as_bytes())
        {
            if q.insert(key.into_owned(), value.into_owned()).is_some() {
                return bad_request("Duplicate search parameter");
            }
        }
        let Some(query_text) = q
            .remove("q")
            .filter(|s| !s.trim().is_empty() && s.chars().count() <= 200)
        else {
            return bad_request("Expected 1 to 200 characters in q");
        };
        if ["sessionId", "projectId"]
            .iter()
            .filter_map(|key| q.get(*key))
            .any(|id| id.trim().is_empty() || id.chars().count() > 200)
        {
            return bad_request("Invalid search scope");
        }
        if !matches!(
            q.get("role").map(String::as_str),
            None | Some("pm" | "agent" | "orchestrator")
        ) {
            return bad_request("Invalid role");
        }
        let has_speaker = q.contains_key("speaker");
        if has_speaker
            && let crate::capability::State::Unavailable(reason) =
                crate::capability::conversation_quote_state(&ctx.capability_probe)
        {
            return Some(crate::capability::unavailable_response(
                crate::capability::Capability::SessionsConversationQuote,
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if !matches!(q.get("speaker").map(String::as_str), None | Some("owner")) {
            return bad_request("Invalid speaker");
        }
        let exclude_archived = match q.get("includeArchived").map(String::as_str) {
            None | Some("true") => false,
            Some("false") => true,
            _ => return bad_request("Invalid includeArchived"),
        };
        let limit = match q.get("limit") {
            None => 20,
            Some(raw) => match raw.parse::<usize>() {
                Ok(n @ 1..=100) => n,
                _ => return bad_request("Invalid limit"),
            },
        };
        let cursor = match q.get("cursor") {
            None => None,
            Some(raw)
                if (1..=16).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_digit()) =>
            {
                raw.parse::<i64>().ok()
            }
            _ => return bad_request("Invalid search cursor"),
        };
        if q.get("speaker").map(String::as_str) == Some("owner") {
            return Some(
                crate::conversation_recall::handle_owner_transcript_search(
                    ctx,
                    crate::conversation_recall::OwnerTranscriptSearchRequest {
                        query_text,
                        project_id: q.remove("projectId"),
                        session_id: q.remove("sessionId"),
                        role: q.remove("role"),
                        exclude_archived,
                        limit,
                        cursor,
                    },
                )
                .await,
            );
        }
        let recall_scope = match &ctx.recall_scope {
            Ok(scope) => scope.clone(),
            Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
        };
        let requested_project = q.remove("projectId");
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            if let Some(req_pid) = requested_project.as_deref()
                && recall_scope.is_restricted()
                && !recall_scope.allows(Some(req_pid), &aliases)
            {
                return Ok(af_desk_db::TranscriptSearchResponse {
                    query: query_text.trim().to_string(),
                    hits: Vec::new(),
                    next_cursor: None,
                });
            }
            let scope = af_desk_db::TranscriptSearchScope {
                project_id: None,
                session_id: q.get("sessionId").map(String::as_str),
                role: q.get("role").map(String::as_str),
                exclude_archived,
            };
            db.search_transcripts_scoped(
                query_text.trim(),
                scope,
                limit,
                cursor,
                |row_project_id| {
                    let allowed = recall_scope.allows(row_project_id, &aliases);
                    let matches_requested = requested_project.as_deref().is_none_or(|req_pid| {
                        row_project_id.is_some_and(|row_pid| {
                            crate::approved_recall::RecallProjectScope::same_project_id(
                                req_pid, row_pid, &aliases,
                            )
                        })
                    });
                    allowed && matches_requested
                },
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
