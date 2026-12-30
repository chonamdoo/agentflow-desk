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
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let status = q.get("status").cloned();
        let session_id = q.get("sessionId").cloned();
        let project_id = q.get("projectId").cloned();
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(200);
        let af_view = ctx.af_attach.clone();
        let show_computed =
            matches!(status.as_deref(), None | Some("open")) && session_id.is_none();
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            let mut computed = if show_computed {
                af_view
                    .as_ref()
                    .map(|view| {
                        view.computed_inbox(
                            project_id.as_deref().filter(|_| !scope.is_restricted()),
                        )
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            if scope.is_restricted() {
                computed.retain(|item| {
                    item.project_id.is_some()
                        && scope.allows_requested(
                            project_id.as_deref(),
                            item.project_id.as_deref(),
                            &registry,
                        )
                });
            }
            let db_project_filter = if scope.is_restricted() {
                None
            } else {
                project_id.clone().map(|mut id| {
                    registry.storage_id(&mut id);
                    id
                })
            };
            let mut items = db.list_inbox_for_session(
                status.as_deref(),
                db_project_filter.as_deref(),
                session_id.as_deref(),
                scope.owned_ids(project_id.as_deref(), &registry).as_deref(),
                limit,
            )?;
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
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let af_view = ctx.af_attach.clone();
        let res = run_db(ctx.db, move |db| {
            let mut computed = af_view
                .as_ref()
                .map(|view| view.computed_inbox(None))
                .unwrap_or_default();
            let mut counts = if scope.is_restricted() {
                let registry = Registry::aliases(db)?;
                computed.retain(|item| scope.allows(item.project_id.as_deref(), &registry));
                db.inbox_counts_in_projects(scope.owned_ids(None, &registry).as_deref())?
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
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let id = try_decode_uri_component(id);
        let id = id.as_str();
        if id.starts_with(AF_INBOX_ID_PREFIX) {
            let af_view = ctx.af_attach.clone();
            let target_id = id.to_string();
            let found = run_db(ctx.db, move |db| {
                let Some(found) = af_view.as_ref().and_then(|view| {
                    view.computed_inbox(None)
                        .into_iter()
                        .find(|item| item.id == target_id)
                }) else {
                    return Ok(None);
                };
                if scope.is_restricted() {
                    let aliases = Registry::aliases(db)?;
                    if !scope.allows(found.project_id.as_deref(), &aliases) {
                        return Ok(None);
                    }
                }
                Ok(Some(found))
            })
            .await
            .ok()
            .flatten();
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
            let mut item = db.get_inbox_item(&item_id).map_err(|err| match err {
                af_desk_db::DbError::NotFound { .. } if scope.is_restricted() => {
                    af_desk_db::DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {item_id} not found"),
                    }
                }
                other => other,
            })?;
            if scope.is_restricted()
                && !crate::mobile_project_scope::inbox_item_in_scope(db, &aliases, &scope, &item)?
            {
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
        let recall_scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let requested_project = q.remove("projectId");
        let res = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let stored_project = requested_project.clone().map(|mut id| {
                aliases.storage_id(&mut id);
                id
            });
            let scope = af_desk_db::TranscriptSearchScope {
                project_id: stored_project
                    .as_deref()
                    .filter(|_| !recall_scope.is_restricted()),
                session_id: q.get("sessionId").map(String::as_str),
                role: q.get("role").map(String::as_str),
                exclude_archived,
                restricted_scope: recall_scope.is_restricted(),
            };
            db.search_transcripts_scoped(query_text.trim(), scope, limit, cursor, |project_id| {
                !recall_scope.is_restricted()
                    || recall_scope.allows_requested(
                        requested_project.as_deref(),
                        project_id,
                        &aliases,
                    )
            })
        })
        .await;
        return Some(match res {
            Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
}
