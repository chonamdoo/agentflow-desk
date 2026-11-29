use std::path::Path;

use af_desk_db::{
    DbError, DeskDb, KNOWN_PROVIDER_IDS, SessionRecord, read_disabled_providers,
    read_settings_json, resolve_enabled_provider,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

fn resolve_session_body_with_enabled_provider(
    db: &DeskDb,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    let settings = read_settings_json(data_dir);
    let disabled = read_disabled_providers(data_dir);
    let requested = body.get("provider").and_then(Value::as_str);

    let mut fallback: Vec<String> = Vec::new();
    if let Some(pid) = project_id
        && let Ok(project) = db.get_project(pid)
        && let Some(def) = project.default_provider
        && !def.trim().is_empty()
    {
        fallback.push(def);
    }
    if let Some(role_prov) = settings
        .get("providers")
        .and_then(|p| {
            p.get("roles")
                .and_then(|r| r.get(role))
                .or_else(|| p.get(role))
        })
        .and_then(|r| r.get("provider"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        fallback.push(role_prov.to_string());
    }
    if let Some(default_prov) = settings
        .get("providers")
        .and_then(|p| p.get("default"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        fallback.push(default_prov.to_string());
    }
    for id in KNOWN_PROVIDER_IDS {
        if !fallback.iter().any(|existing| existing == id) {
            fallback.push((*id).to_string());
        }
    }
    let fallback_refs: Vec<&str> = fallback.iter().map(String::as_str).collect();
    let chosen = resolve_enabled_provider(requested, &disabled, &fallback_refs)?;

    let mut out = if body.is_object() {
        body.clone()
    } else {
        json!({})
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("provider".to_string(), Value::String(chosen));
    }
    Ok(out)
}

fn ensure_role_session_with_enabled_provider(
    db: &DeskDb,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    force_new: bool,
    body: &Value,
) -> Result<(SessionRecord, i64), DbError> {
    if !force_new && db.active_role_session_id(role, project_id)?.is_some() {
        return db.ensure_role_session(role, project_id, false, body);
    }
    let resolved =
        resolve_session_body_with_enabled_provider(db, data_dir, role, project_id, body)?;
    db.ensure_role_session(role, project_id, force_new, &resolved)
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if path == "/sessions" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let role = body
                .get("role")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("worker");
            let project_id = body
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let resolved =
                resolve_session_body_with_enabled_provider(db, &data_dir, role, project_id, &body)?;
            db.create_session(&resolved)
        })
        .await;
        return Some(match res {
            Ok((session, seq)) => json_response_opts(
                StatusCode::CREATED,
                &json!({
                    "status": "started",
                    "sessionId": session.id,
                    "session": session,
                    "seq": seq
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = path.strip_prefix("/sessions/") {
        let mut parts = rest.splitn(2, '/');
        let sid = parts.next()?.to_string();
        if sid.is_empty() {
            return None;
        }
        let sub = parts.next();

        if sub.is_none() && *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.update_session(&sid, &body)).await;
            return Some(match res {
                Ok((session, _seq)) => {
                    json_response_opts(StatusCode::OK, &session, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }

        if let Some(action) = sub {
            if let Some(qrest) = action.strip_prefix("queue") {
                return handle_queue(method, sid, qrest, ctx).await;
            }
            if matches!(
                action,
                "messages"
                    | "steer"
                    | "interrupt"
                    | "compact"
                    | "respond"
                    | "stop"
                    | "handoff"
                    | "review"
                    | "side-chat"
                    | "promote"
            ) && *method == Method::POST
            {
                let body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let act = action.to_string();
                let res = run_db(ctx.db, move |db| {
                    db.append_session_turn_message(&sid, &act, &body)
                })
                .await;
                return Some(match res {
                    Ok(val) => json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if action == "fork" && *method == Method::POST {
                let body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let res = run_db(ctx.db, move |db| db.fork_session(&sid, &body)).await;
                return Some(match res {
                    Ok((session, seq)) => json_response_opts(
                        StatusCode::CREATED,
                        &json!({ "session": session, "seq": seq }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if (action == "archive" || action == "unarchive") && *method == Method::POST {
                let archive = action == "archive";
                let res = run_db(ctx.db, move |db| db.set_session_archived(&sid, archive)).await;
                return Some(match res {
                    Ok((session, seq)) => json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "session": session,
                            "worktree": {
                                "status": "none",
                                "message": null,
                                "unpushed": null
                            },
                            "seq": seq
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
        }
        return None;
    }

    if let Some(rest) = path.strip_prefix("/inbox/") {
        if (rest == "dismiss" || rest == "restore") && *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let mut ids: Vec<String> = Vec::new();
            if let Some(id) = body.get("id").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
            if let Some(arr) = body.get("ids").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        ids.push(s.to_string());
                    }
                }
            }
            let target = if rest == "dismiss" {
                "dismissed"
            } else {
                "open"
            };
            let res = run_db(ctx.db, move |db| db.mutate_inbox_items(&ids, target, None)).await;
            return Some(match res {
                Ok(updated) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "updated": updated }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(iid) = rest.strip_suffix("/resolve")
            && *method == Method::POST
        {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let id = iid.to_string();
            let res = run_db(ctx.db, move |db| {
                let ids = vec![id.clone()];
                let count = db.mutate_inbox_items(&ids, "resolved", Some(&body))?;
                if count == 0 {
                    return Err(af_desk_db::DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {id} not found"),
                    });
                }
                db.get_inbox_item(&id)
            })
            .await;
            return Some(match res {
                Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(iid) = rest.strip_suffix("/retry")
            && *method == Method::POST
        {
            let id = iid.to_string();
            let res = run_db(ctx.db, move |db| db.retry_inbox_item(&id)).await;
            return Some(match res {
                Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        return None;
    }

    if path.starts_with("/orchestration") {
        return handle_orchestration(method, path, ctx).await;
    }
    if path == "/conflicts" || path.starts_with("/conflicts/") {
        return handle_conflicts(method, path, ctx).await;
    }

    None
}

async fn handle_queue(
    method: &Method,
    sid: String,
    qrest: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if qrest.is_empty() && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let sender = body
            .get("sender")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let input = body.get("input").cloned().unwrap_or(body);
        let res = run_db(ctx.db, move |db| {
            db.enqueue_session_message(&sid, &input, sender.as_deref())
        })
        .await;
        return Some(match res {
            Ok((created, messages)) => json_response_opts(
                StatusCode::CREATED,
                &json!({ "message": created, "messages": messages }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    let msg_part = qrest.strip_prefix('/')?;
    if let Some(mid) = msg_part.strip_suffix("/send-now")
        && *method == Method::POST
    {
        let mid_owned = mid.to_string();
        let res = run_db(ctx.db, move |db| {
            db.delete_or_send_queued_message(&sid, &mid_owned, true)
        })
        .await;
        return Some(match res {
            Ok((popped, messages)) => json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "sent": popped, "messages": messages }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if !msg_part.contains('/') {
        let mid_owned = msg_part.to_string();
        if *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let input = body.get("input").cloned().unwrap_or(body);
            let res = run_db(ctx.db, move |db| {
                db.update_queued_message(&sid, &mid_owned, &input)
            })
            .await;
            return Some(match res {
                Ok(messages) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "messages": messages }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::DELETE {
            let res = run_db(ctx.db, move |db| {
                db.delete_or_send_queued_message(&sid, &mid_owned, false)
            })
            .await;
            return Some(match res {
                Ok((_, messages)) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "messages": messages }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    None
}

async fn handle_orchestration(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let sub = path.strip_prefix("/orchestration").unwrap_or("");
    if matches!(
        (method, sub),
        (&Method::GET, "/orchestrator") | (&Method::POST, "/orchestrator")
    ) || (*method == Method::POST && sub == "/orchestrator/start-fresh")
    {
        let body = if *method == Method::POST {
            match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            }
        } else {
            json!({})
        };
        let force_new = sub == "/orchestrator/start-fresh";
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            ensure_role_session_with_enabled_provider(
                db,
                &data_dir,
                "orchestrator",
                None,
                force_new,
                &body,
            )
        })
        .await;
        return Some(match res {
            Ok((session, seq)) => json_response_opts(
                StatusCode::OK,
                &json!({ "session": session, "seq": seq }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if *method == Method::POST && matches!(sub, "/orchestrator/messages" | "/home/project-request")
    {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let (session, _) = ensure_role_session_with_enabled_provider(
                db,
                &data_dir,
                "orchestrator",
                None,
                false,
                &json!({}),
            )?;
            db.append_session_turn_message(&session.id, "messages", &body)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if let Some(rest) = sub.strip_prefix("/projects/")
        && let Some((pid, tail)) = rest.split_once('/')
    {
        let project_id = pid.to_string();
        if tail == "status" && *method == Method::GET {
            let res = run_db(ctx.db, move |db| {
                let project = db.get_project(&project_id)?;
                let sessions = db.list_sessions(Some(&project.id), None, None, false)?;
                Ok(json!({ "project": project, "sessions": sessions }))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if matches!(tail, "pm" | "pm/start-fresh") && matches!(*method, Method::GET | Method::POST)
        {
            let body = if *method == Method::POST {
                match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                }
            } else {
                json!({})
            };
            let force_new = tail == "pm/start-fresh";
            let data_dir = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_project(&project_id)?;
                ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    "pm",
                    Some(&project_id),
                    force_new,
                    &body,
                )
            })
            .await;
            return Some(match res {
                Ok((session, seq)) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "session": session, "seq": seq }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if tail == "pm/messages" && *method == Method::POST {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let data_dir = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                let (session, _) = ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    "pm",
                    Some(&project_id),
                    false,
                    &json!({}),
                )?;
                db.append_session_turn_message(&session.id, "messages", &body)
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    if sub == "/overview" && *method == Method::GET {
        let res = run_db(ctx.db, |db| {
            let (orch, pms) = db.role_session_refs()?;
            let notices = db.list_notices(None)?;
            let conflicts = db.list_conflicts(None)?;
            Ok(json!({
                "orchestrator": orch,
                "pms": pms,
                "notices": notices,
                "conflicts": conflicts
            }))
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if sub == "/roles" && *method == Method::GET {
        let res = run_db(ctx.db, |db| {
            let (orch, pms) = db.role_session_refs()?;
            Ok(json!({ "orchestrator": orch, "pms": pms }))
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if sub == "/notices" && *method == Method::GET {
        let q = parse_query_map(ctx.raw_query);
        let pid = q.get("projectId").cloned();
        let res = run_db(ctx.db, move |db| db.list_notices(pid.as_deref())).await;
        return Some(match res {
            Ok(v) => json_response_opts(
                StatusCode::OK,
                &json!({ "notices": v }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    None
}

async fn handle_conflicts(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if path == "/conflicts" && *method == Method::GET {
        let q = parse_query_map(ctx.raw_query);
        let pid = q.get("projectId").cloned();
        let res = run_db(ctx.db, move |db| db.list_conflicts(pid.as_deref())).await;
        return Some(match res {
            Ok(list) => json_response_opts(
                StatusCode::OK,
                &json!({ "conflicts": list }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if let Some(rest) = path.strip_prefix("/conflicts/") {
        if let Some(cid) = rest.strip_suffix("/resolve")
            && *method == Method::POST
        {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let id = cid.to_string();
            let res = run_db(ctx.db, move |db| db.resolve_conflict(&id, &body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !rest.contains('/') && *method == Method::GET {
            let id = rest.to_string();
            let res = run_db(ctx.db, move |db| {
                let all = db.list_conflicts(None)?;
                all.into_iter()
                    .find(|c| c.get("id").and_then(Value::as_str) == Some(&id))
                    .ok_or_else(|| af_desk_db::DbError::NotFound {
                        code: "conflict_not_found",
                        message: format!("Conflict {id} not found"),
                    })
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    None
}
