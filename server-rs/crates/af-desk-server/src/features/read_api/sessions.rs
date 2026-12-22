use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use af_desk_db::DbError;
use bytes::Bytes;
use http::StatusCode;
use http::header::{CACHE_CONTROL, HeaderValue};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::projects::{list_folder_tree, read_slash_commands_for_context};
#[cfg(windows)]
use crate::routes_batch1::resolve_contained_path;
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_wave0::{json_error_opts, json_response_opts};

use super::registry::Registry;

const MAX_READ_FILE_BYTES: usize = 1024 * 1024;

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    let scope = match &ctx.recall_scope {
        Ok(scope) => scope.clone(),
        Err(err) => return Some(err.clone().into_response(ctx.csp_host, ctx.skip_csp)),
    };
    if path == "/sessions" {
        let q = parse_query_map(ctx.raw_query);
        let project_id = q.get("projectId").cloned();
        let role = q.get("role").cloned();
        let status = q.get("status").cloned();
        let include_archived = q.get("archived").is_some_and(|v| v == "true");
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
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
            let mut sessions = db.list_visible_sessions(
                db_project_filter.as_deref(),
                role.as_deref(),
                status.as_deref(),
                include_archived,
            )?;
            if scope.is_restricted() {
                sessions.retain(|session| {
                    let allowed = scope.allows(session.project_id.as_deref(), &registry);
                    let matches_requested = project_id.as_deref().is_none_or(|req_pid| {
                        session.project_id.as_deref().is_some_and(|sess_pid| {
                            crate::approved_recall::RecallProjectScope::same_project_id(
                                req_pid, sess_pid, &registry,
                            )
                        })
                    });
                    allowed && matches_requested
                });
            }
            for session in &mut sessions {
                registry.session(session);
            }
            Ok(sessions)
        })
        .await;
        return Some(match res {
            Ok(list) => json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    if path == "/sessions/resumable" {
        let res = run_db(ctx.db, move |db| {
            let mut sessions = db.list_resumable_sessions()?;
            let registry = Registry::aliases(db)?;
            if scope.is_restricted() {
                sessions.retain(|session| scope.allows(session.project_id.as_deref(), &registry));
            }
            for session in &mut sessions {
                if let Some(id) = &mut session.project_id {
                    registry.public_id(id);
                }
            }
            Ok(sessions)
        })
        .await;
        return Some(match res {
            Ok(sessions) => json_response_opts(
                StatusCode::OK,
                &json!({ "sessions": sessions }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, ctx),
        });
    }

    let rest = path.strip_prefix("/sessions/")?;
    let mut parts = rest.splitn(2, '/');
    let id = parts.next()?.to_string();
    if id.is_empty() {
        return None;
    }
    let sub = parts.next();
    let is_owner_recall_source = sub.is_some_and(|tail| {
        tail.strip_prefix("items/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(_, suffix)| suffix == "source")
    });
    let is_handled_session_read = matches!(
        sub,
        None | Some("snapshot" | "queue" | "export" | "commands" | "files" | "files/content")
    ) || sub.is_some_and(|tail| {
        tail.strip_prefix("threads/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(tid, suffix)| !tid.is_empty() && suffix == "items")
    });
    if scope.is_restricted() && is_handled_session_read && !is_owner_recall_source {
        let sid_check = id.clone();
        let scope_check = scope.clone();
        let check = run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            if !crate::mobile_project_scope::session_in_scope(
                db,
                &aliases,
                &scope_check,
                &sid_check,
            )? {
                return Err(DbError::NotFound {
                    code: "session_not_found",
                    message: format!("No session {sid_check}"),
                });
            }
            Ok(())
        })
        .await;
        if let Err(err) = check {
            return Some(db_error_response(err, ctx));
        }
    }

    match sub {
        None => {
            let data_dir = ctx.data_dir.to_path_buf();
            let subagent_control = ctx.subagent_control.clone();
            let res = run_db(ctx.db, move |db| {
                let mut session = db.get_session(&id)?;
                session.validate_wire_role()?;
                let raw_project_id = session.project_id.clone();
                let aliases = Registry::aliases(db)?;
                let threads = db.list_threads(&id)?;
                let turns = db.list_turns(&id)?;
                let mut items = db.list_items(&id)?;
                for rec in &mut items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                }
                let queued = db.list_queued_messages(&id)?;
                let attached_control = subagent_control.as_ref().is_some_and(|ctrl| {
                    ctrl.coordinator.enrich_items_for_http(
                        &crate::subagent_control::HttpEnrichContext {
                            db,
                            data_dir: &data_dir,
                            session: &session,
                            raw_project_id: raw_project_id.as_deref(),
                            aliases: &aliases,
                            threads: &threads,
                        },
                        &mut items,
                        ctrl,
                    )
                });
                aliases.session(&mut session);
                Ok((
                    json!({
                        "session": session,
                        "threads": threads,
                        "turns": turns,
                        "items": items,
                        "queuedMessages": queued,
                    }),
                    attached_control,
                ))
            })
            .await;
            Some(match res {
                Ok((detail, attached_control)) => {
                    let mut resp =
                        json_response_opts(StatusCode::OK, &detail, ctx.csp_host, ctx.skip_csp);
                    if attached_control {
                        resp.headers_mut()
                            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    }
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("snapshot") => {
            let q = parse_query_map(ctx.raw_query);
            let data_dir = ctx.data_dir.to_path_buf();
            let subagent_control = ctx.subagent_control.clone();
            let res = run_db(ctx.db, move |db| {
                let invalid = || DbError::InvalidInput {
                    code: "invalid_query",
                    message: "Invalid transcript window".into(),
                };
                let limit = q
                    .get("turns")
                    .map(|v| v.parse::<usize>())
                    .transpose()
                    .map_err(|_| invalid())?;
                let count = match q
                    .get("countEarlier")
                    .map(|v| v.to_ascii_lowercase())
                    .as_deref()
                {
                    None | Some("true" | "1" | "yes" | "on" | "y" | "enabled") => true,
                    Some("false" | "0" | "no" | "off" | "n" | "disabled") => false,
                    _ => return Err(invalid()),
                };
                if limit.is_none() && (q.contains_key("before") || q.contains_key("item")) {
                    return Err(invalid());
                }
                let mut snapshot = db.session_snapshot(
                    &id,
                    limit.map(|turns| af_desk_db::read::SnapshotQuery {
                        turns,
                        before: q.get("before").map(String::as_str),
                        item: q.get("item").map(String::as_str),
                        count_earlier: count,
                    }),
                )?;
                let raw_project_id = snapshot.session.project_id.clone();
                let aliases = Registry::aliases(db)?;
                for rec in &mut snapshot.items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                }
                if let Some(focused) = snapshot.focused.as_mut() {
                    for rec in &mut focused.items {
                        crate::utility_model::normalize_legacy_utility_followups(
                            std::slice::from_mut(&mut rec.item),
                        );
                    }
                }
                let mut attached_control = false;
                if let Some(ctrl) = subagent_control.as_ref() {
                    if ctrl.coordinator.enrich_items_for_http(
                        &crate::subagent_control::HttpEnrichContext {
                            db,
                            data_dir: &data_dir,
                            session: &snapshot.session,
                            raw_project_id: raw_project_id.as_deref(),
                            aliases: &aliases,
                            threads: &snapshot.threads,
                        },
                        &mut snapshot.items,
                        ctrl,
                    ) {
                        attached_control = true;
                    }
                    if let Some(focused) = snapshot.focused.as_mut()
                        && ctrl.coordinator.enrich_items_for_http(
                            &crate::subagent_control::HttpEnrichContext {
                                db,
                                data_dir: &data_dir,
                                session: &snapshot.session,
                                raw_project_id: raw_project_id.as_deref(),
                                aliases: &aliases,
                                threads: &focused.threads,
                            },
                            &mut focused.items,
                            ctrl,
                        )
                    {
                        attached_control = true;
                    }
                }
                aliases.session(&mut snapshot.session);
                Ok((snapshot, attached_control))
            })
            .await;
            Some(match res {
                Ok((snap, attached_control)) => {
                    let mut resp =
                        json_response_opts(StatusCode::OK, &snap, ctx.csp_host, ctx.skip_csp);
                    if attached_control {
                        resp.headers_mut()
                            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    }
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("queue") => {
            let res = run_db(ctx.db, move |db| {
                db.get_session(&id)?.validate_wire_role()?;
                db.list_queued_messages(&id)
            })
            .await;
            Some(match res {
                Ok(messages) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "messages": messages }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("export") => {
            let res = run_db(ctx.db, move |db| {
                let mut session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Registry::aliases(db)?.session(&mut session);
                let threads = db.list_threads(&id)?;
                let turns = db.list_turns(&id)?;
                let mut items = db.list_items(&id)?;
                for rec in &mut items {
                    crate::utility_model::normalize_legacy_utility_followups(std::slice::from_mut(
                        &mut rec.item,
                    ));
                }
                Ok(
                    crate::features::read_api::session_export::build_session_export_payload(
                        &session, &threads, &turns, &items,
                    ),
                )
            })
            .await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        Some("commands") => {
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let is_projectless_role = session.role.trim().eq_ignore_ascii_case("orchestrator")
                || session.session_mode.is_some();
            let data_dir = ctx.data_dir.to_path_buf();
            let cmds = if is_projectless_role {
                tokio::task::spawn_blocking(move || {
                    read_slash_commands_for_context(None, Some(&data_dir), true)
                })
                .await
                .unwrap_or_default()
            } else {
                let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                    ctx.db,
                    ctx.data_dir,
                    &session,
                )
                .await
                {
                    Ok(dir) => dir,
                    Err((code, msg)) => {
                        return Some(json_error_opts(
                            StatusCode::NOT_FOUND,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let folder_path = PathBuf::from(&folder);
                tokio::task::spawn_blocking(move || {
                    read_slash_commands_for_context(Some(&folder_path), Some(&data_dir), false)
                })
                .await
                .unwrap_or_default()
            };
            Some(json_response_opts(
                StatusCode::OK,
                &cmds,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some("files") => {
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                ctx.db,
                ctx.data_dir,
                &session,
            )
            .await
            {
                Ok(dir) => dir,
                Err((code, msg)) => {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            Some(match list_folder_tree(Path::new(&folder)) {
                Ok(resp) => json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp),
                Err((code, msg)) => json_error_opts(
                    StatusCode::NOT_FOUND,
                    code,
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            })
        }
        Some("files/content") => {
            let q = parse_query_map(ctx.raw_query);
            let Some(req_path) = q.get("path").filter(|s| !s.is_empty()).cloned() else {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing path query parameter",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            let res = run_db(ctx.db, move |db| {
                let session = db.get_session(&id)?;
                session.validate_wire_role()?;
                Ok(session)
            })
            .await;
            let session = match res {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            let folder = match crate::session_runner::resolve_session_read_workspace_dir(
                ctx.db,
                ctx.data_dir,
                &session,
            )
            .await
            {
                Ok(dir) => dir,
                Err((code, msg)) => {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            Some(read_session_file_content(
                Path::new(&folder),
                &req_path,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Some(tail) => handle_nested_thread_or_item(&id, tail, ctx).await,
    }
}

async fn handle_nested_thread_or_item(
    session_id: &str,
    tail: &str,
    ctx: &Batch1Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if let Some(after_threads) = tail.strip_prefix("threads/")
        && let Some((thread_id, suffix)) = after_threads.split_once('/')
        && suffix == "items"
        && !thread_id.is_empty()
    {
        let q = parse_query_map(ctx.raw_query);
        let limit = q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(100);
        let offset = q
            .get("offset")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let sid = session_id.to_string();
        let tid = thread_id.to_string();
        let data_dir = ctx.data_dir.to_path_buf();
        let subagent_control = ctx.subagent_control.clone();
        let res = run_db(ctx.db, move |db| {
            let session = db.get_session(&sid)?;
            session.validate_wire_role()?;
            let mut page = db.list_thread_items(&sid, &tid, limit, offset)?;
            let attached_control = if let Some(ctrl) = subagent_control.as_ref() {
                let aliases = Registry::aliases(db)?;
                let threads = db.list_threads(&sid)?;
                ctrl.coordinator.enrich_items_for_http(
                    &crate::subagent_control::HttpEnrichContext {
                        db,
                        data_dir: &data_dir,
                        session: &session,
                        raw_project_id: session.project_id.as_deref(),
                        aliases: &aliases,
                        threads: &threads,
                    },
                    &mut page.items,
                    ctrl,
                )
            } else {
                false
            };
            Ok((page, attached_control))
        })
        .await;
        return Some(match res {
            Ok((page, attached_control)) => {
                let mut resp =
                    json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp);
                if attached_control {
                    resp.headers_mut()
                        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
                }
                resp
            }
            Err(err) => db_error_response(err, ctx),
        });
    }

    if let Some(after_items) = tail.strip_prefix("items/")
        && let Some((item_id, suffix)) = after_items.split_once('/')
        && suffix == "source"
        && !item_id.is_empty()
    {
        return Some(
            crate::conversation_recall::handle_get_item_source(session_id, item_id, ctx).await,
        );
    }

    if let Some(after_items) = tail.strip_prefix("items/")
        && let Some((item_id, suffix)) = after_items.split_once('/')
        && suffix == "output"
        && !item_id.is_empty()
    {
        let sid = session_id.to_string();
        let iid = item_id.to_string();
        let res = run_db(ctx.db, move |db| {
            db.get_session(&sid)?.validate_wire_role()?;
            let record = db.get_item(&sid, &iid)?;
            let kind = record
                .item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if kind != "tool_call" {
                return Err(DbError::InvalidInput {
                    code: "no_output",
                    message: "Only tool calls have output".to_string(),
                });
            }
            let output = record.item.get("output");
            let text = output
                .and_then(|o| o.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let total_bytes = text.len() as u64;
            let truncated = output
                .and_then(|o| o.get("truncated"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let output_bytes = output
                .and_then(|o| o.get("totalBytes"))
                .and_then(Value::as_u64)
                .unwrap_or(total_bytes)
                .max(total_bytes);
            Ok(json!({
                "itemId": iid,
                "text": text,
                "totalBytes": total_bytes,
                "truncated": truncated,
                "outputBytes": output_bytes,
            }))
        })
        .await;
        return Some(match res {
            Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, ctx),
        });
    }

    None
}

#[cfg(not(windows))]
fn resolve_session_file_contained_path(
    root: &Path,
    rel: &str,
) -> Result<PathBuf, (&'static str, String)> {
    if rel.contains('\0') {
        return Err(("invalid_path", "Path contains null byte".to_string()));
    }
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "folder_not_found",
            format!("Folder not found: {}", root.display()),
        )
    })?;
    let rel_path = Path::new(rel.trim_start_matches('/'));
    let mut joined = canon_root.clone();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(("invalid_path", "Path escapes root directory".to_string()));
            }
        }
    }
    if joined.exists() {
        let canon_target = fs::canonicalize(&joined)
            .map_err(|_| ("file_not_found", "No such file".to_string()))?;
        if !canon_target.starts_with(&canon_root) {
            return Err(("invalid_path", "Path escapes root directory".to_string()));
        }
        Ok(canon_target)
    } else {
        Ok(joined)
    }
}

#[cfg(windows)]
fn resolve_session_file_contained_path(
    root: &Path,
    rel: &str,
) -> Result<PathBuf, (&'static str, String)> {
    resolve_contained_path(root, rel)
}

fn read_session_file_content(
    root: &Path,
    req_path: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let target = match resolve_session_file_contained_path(root, req_path) {
        Ok(p) => p,
        Err((code, msg)) => {
            let status = if code == "invalid_path" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            return json_error_opts(status, code, &msg, csp_host, skip_csp);
        }
    };
    let Ok(meta) = fs::metadata(&target) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "file_not_found",
            "No such file",
            csp_host,
            skip_csp,
        );
    };
    if !meta.is_file() {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "file_not_found",
            "No such file",
            csp_host,
            skip_csp,
        );
    }
    let size_bytes = meta.len();
    let Ok(mut file) = fs::File::open(&target) else {
        return json_error_opts(
            StatusCode::NOT_FOUND,
            "file_not_found",
            "No such file",
            csp_host,
            skip_csp,
        );
    };
    let mut buf = vec![0u8; MAX_READ_FILE_BYTES.min(size_bytes as usize)];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    let binary = buf.iter().take(8_000).any(|&b| b == 0);
    let content = if binary {
        String::new()
    } else {
        String::from_utf8_lossy(&buf).into_owned()
    };
    #[cfg(windows)]
    let response_path = req_path.replace('\\', "/");
    #[cfg(not(windows))]
    let response_path = req_path.to_string();
    let payload = json!({
        "path": response_path,
        "content": content,
        "sizeBytes": size_bytes,
        "binary": binary,
        "truncated": size_bytes > MAX_READ_FILE_BYTES as u64,
    });
    json_response_opts(StatusCode::OK, &payload, csp_host, skip_csp)
}
