use std::path::Path;
use std::sync::Arc;

use af_desk_db::write_sessions::normalize_session_provider_id;
use af_desk_db::{
    DbError, DeskDb, SessionRecord, is_provider_disabled, read_disabled_providers,
    resolve_session_body_with_enabled_provider,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch4::sync_db_events_and_notify;
use crate::routes_wave0::json_response_opts;
use crate::session_runner::{SpawnTurnParams, cancel_active_turn, spawn_session_turn};

fn extract_prompt_text(body: &Value) -> Option<String> {
    if let Some(text) = body
        .get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| body.get("text"))
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(text.to_string());
    }
    let attachments = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())?;
    let labels: Vec<String> = attachments
        .iter()
        .filter_map(|att| {
            att.get("name")
                .or_else(|| att.get("filename"))
                .or_else(|| att.get("path"))
                .or_else(|| att.get("url"))
                .or_else(|| att.get("kind"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .collect();
    if labels.is_empty() {
        Some(format!("User sent {} attachment(s).", attachments.len()))
    } else {
        Some(format!(
            "User sent {} attachment(s): {}",
            attachments.len(),
            labels.join(", ")
        ))
    }
}

async fn dispatch_session_turn_action(
    ctx: &Batch3Context<'_>,
    sid: String,
    action: String,
    body: Value,
) -> Result<Value, DbError> {
    let selection = if action == "messages" {
        ctx.chat_model_selection(&body).await?
    } else {
        None
    };
    let lock = ctx.state.session_lock(&sid);
    let _guard = lock.lock().await;

    if matches!(action.as_str(), "interrupt" | "stop" | "compact") {
        cancel_active_turn(ctx.state, &sid);
    }
    let act = action.clone();
    let sid_c = sid.clone();
    let (val, spawn_info) = run_db(ctx.db, move |db| {
        let val = db.append_session_turn_with_model(&sid_c, &act, &body, selection.as_ref())?;
        if !matches!(act.as_str(), "interrupt" | "stop" | "compact")
            && let Some(prompt) = extract_prompt_text(&body)
        {
            let session = db.get_session(&sid_c)?;
            let thread_id = val
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or(&sid_c)
                .to_string();
            let turn_id = val
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Ok((val, Some((session, thread_id, turn_id, prompt))))
        } else {
            Ok((val, None))
        }
    })
    .await?;

    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    if let Some((session, thread_id, turn_id, prompt)) = spawn_info {
        spawn_session_turn(SpawnTurnParams {
            db: Arc::clone(ctx.db),
            state: Arc::clone(ctx.state),
            realtime: Arc::clone(ctx.realtime),
            data_dir: ctx.data_dir.to_path_buf(),
            session,
            thread_id,
            turn_id,
            prompt,
            is_queued_recovery: false,
        });
    }
    Ok(val)
}

fn find_last_user_prompt(db: &DeskDb, session_id: &str) -> String {
    if let Ok(items) = db.list_items(session_id) {
        for rec in items.iter().rev() {
            if rec.item.get("kind").and_then(Value::as_str) == Some("user_message")
                && let Some(text) = rec
                    .item
                    .get("input")
                    .and_then(|v| v.get("text"))
                    .or_else(|| rec.item.get("text"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            {
                return text.to_string();
            }
        }
    }
    "Continue the previous task.".to_string()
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
        resolve_session_body_with_enabled_provider(db, data_dir, role, project_id, None, body)?;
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
        let body_create = body.clone();
        let created_res = run_db(ctx.db, move |db| {
            let project_id = body_create
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let default_role = if project_id.is_some() {
                "pm"
            } else {
                "worker"
            };
            let role = body_create
                .get("role")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_role);
            let resolved = resolve_session_body_with_enabled_provider(
                db,
                &data_dir,
                role,
                project_id,
                None,
                &body_create,
            )?;
            db.create_session(&resolved)
        })
        .await;
        let (mut session, mut seq) = match created_res {
            Ok(pair) => pair,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if let Some(prompt) = extract_prompt_text(&body) {
            let lock = ctx.state.session_lock(&session.id);
            let _guard = lock.lock().await;
            let sid_c = session.id.clone();
            let turn_res = run_db(ctx.db, move |db| {
                let turn_val = db.append_session_turn_message(&sid_c, "messages", &body)?;
                let refreshed = db.get_session(&sid_c)?;
                Ok((refreshed, turn_val))
            })
            .await;
            match turn_res {
                Ok((refreshed, turn_val)) => {
                    session = refreshed;
                    seq = turn_val.get("seq").and_then(Value::as_i64).unwrap_or(seq);
                    let thread_id = turn_val
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or(&session.id)
                        .to_string();
                    let turn_id = turn_val
                        .get("turnId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    spawn_session_turn(SpawnTurnParams {
                        db: Arc::clone(ctx.db),
                        state: Arc::clone(ctx.state),
                        realtime: Arc::clone(ctx.realtime),
                        data_dir: ctx.data_dir.to_path_buf(),
                        session: session.clone(),
                        thread_id,
                        turn_id,
                        prompt,
                        is_queued_recovery: false,
                    });
                }
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(json_response_opts(
            StatusCode::CREATED,
            &json!({
                "status": "started",
                "sessionId": session.id,
                "session": session,
                "seq": seq
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(rest) = path.strip_prefix("/sessions/") {
        let mut parts = rest.splitn(2, '/');
        let sid = parts.next()?.to_string();
        if sid.is_empty() {
            return None;
        }
        let sub = parts.next();

        if sub == Some("chat-models") && *method == Method::GET {
            let accounts = run_db(ctx.db, move |db| {
                db.get_session(&sid)?;
                db.list_provider_accounts()
            })
            .await;
            return Some(match accounts {
                Ok(accounts) => ctx.chat_models(&accounts).await,
                Err(err) => db_error_response(err, &b1),
            });
        }

        if sub.is_none() && *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let disabled = read_disabled_providers(ctx.data_dir);
            let res = run_db(ctx.db, move |db| {
                if let Some(Value::String(raw_provider)) = body.get("provider")
                    && let Some(norm) = normalize_session_provider_id(raw_provider)
                {
                    let current = db.get_session(&sid)?;
                    let current_norm = normalize_session_provider_id(&current.provider)
                        .unwrap_or_else(|| current.provider.clone());
                    if norm != current_norm && is_provider_disabled(&norm, &disabled) {
                        return Err(DbError::Conflict {
                            code: "provider_disabled",
                            message: format!(
                                "Provider '{norm}' is disabled in Settings -> Providers"
                            ),
                        });
                    }
                }
                db.update_session(&sid, &body)
            })
            .await;
            if res.is_ok() {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok((session, _seq)) => {
                    json_response_opts(StatusCode::OK, &session, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }

        if let Some(action) = sub {
            if action == "resume-recovery" && *method == Method::POST {
                let lock = ctx.state.session_lock(&sid);
                let _guard = lock.lock().await;
                let has_live_runner = ctx
                    .state
                    .active_turns
                    .lock()
                    .ok()
                    .is_some_and(|guard| guard.contains_key(&sid));
                let sid_c = sid.clone();
                let res = run_db(ctx.db, move |db| {
                    let val = db.resume_session_recovery(&sid_c)?;
                    if has_live_runner {
                        return Ok((val, None));
                    }
                    if val.get("alreadyQueued").and_then(Value::as_bool) == Some(false) {
                        let session = db.get_session(&sid_c)?;
                        let prompt = find_last_user_prompt(db, &sid_c);
                        let thread_id = val
                            .get("threadId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .or_else(|| session.root_thread_id.clone())
                            .unwrap_or_else(|| session.id.clone());
                        let turn_id = val
                            .get("turnId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        Ok((val, Some((session, thread_id, turn_id, prompt))))
                    } else if let Some((thread_id, turn_id, prompt)) =
                        db.next_queued_session_turn(&sid_c)?
                    {
                        let session = db.get_session(&sid_c)?;
                        Ok((val, Some((session, thread_id, turn_id, prompt))))
                    } else {
                        Ok((val, None))
                    }
                })
                .await;
                return Some(match res {
                    Ok((val, spawn_info)) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        if let Some((session, thread_id, turn_id, prompt)) = spawn_info {
                            spawn_session_turn(SpawnTurnParams {
                                db: Arc::clone(ctx.db),
                                state: Arc::clone(ctx.state),
                                realtime: Arc::clone(ctx.realtime),
                                data_dir: ctx.data_dir.to_path_buf(),
                                session,
                                thread_id,
                                turn_id,
                                prompt,
                                is_queued_recovery: true,
                            });
                        }
                        json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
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
                return Some(
                    match dispatch_session_turn_action(ctx, sid, action.to_string(), body).await {
                        Ok(val) => {
                            json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    },
                );
            }
            if action == "fork" && *method == Method::POST {
                let body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let data_dir = ctx.data_dir.to_path_buf();
                let res = run_db(ctx.db, move |db| {
                    let source = db.get_session(&sid)?;
                    let resolved = resolve_session_body_with_enabled_provider(
                        db,
                        &data_dir,
                        &source.role,
                        source.project_id.as_deref(),
                        Some(&source.provider),
                        &body,
                    )?;
                    db.fork_session(&sid, &resolved)
                })
                .await;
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
                let lock = ctx.state.session_lock(&sid);
                let _guard = lock.lock().await;
                if archive {
                    cancel_active_turn(ctx.state, &sid);
                }
                let sid_c = sid.clone();
                let res = run_db(ctx.db, move |db| db.set_session_archived(&sid_c, archive)).await;
                if res.is_ok() {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                }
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
        if force_new
            && let Ok(Some(active_id)) = run_db(ctx.db, |db| {
                db.active_role_session_id("orchestrator", None)
            })
            .await
        {
            cancel_active_turn(ctx.state, &active_id);
        }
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
        if let Ok((_, seq)) = &res
            && *seq > 0
        {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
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
        let ensured = run_db(ctx.db, move |db| {
            ensure_role_session_with_enabled_provider(
                db,
                &data_dir,
                "orchestrator",
                None,
                false,
                &json!({}),
            )
        })
        .await;
        let session = match ensured {
            Ok((session, _)) => session,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        return Some(
            match dispatch_session_turn_action(ctx, session.id, "messages".to_string(), body).await {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            },
        );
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
            if force_new {
                let pid_cancel = project_id.clone();
                if let Ok(Some(active_id)) = run_db(ctx.db, move |db| {
                    db.active_role_session_id("pm", Some(&pid_cancel))
                })
                .await
                {
                    cancel_active_turn(ctx.state, &active_id);
                }
            }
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
            if let Ok((_, seq)) = &res
                && *seq > 0
            {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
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
            let ensured = run_db(ctx.db, move |db| {
                ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    "pm",
                    Some(&project_id),
                    false,
                    &json!({}),
                )
            })
            .await;
            let session = match ensured {
                Ok((session, _)) => session,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            return Some(
                match dispatch_session_turn_action(ctx, session.id, "messages".to_string(), body)
                    .await
                {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                },
            );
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
