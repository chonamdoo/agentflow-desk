use af_desk_db::write::new_uuid;
use af_desk_db::write_bots::ConsumeBotApprovalInput;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::{Batch3Context, check_opt_ssrf_url};
use crate::routes_wave0::json_response_opts;

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/bots").unwrap_or("");
    let b1 = ctx.as_batch1();

    if sub.is_empty() || sub == "/" {
        if *method == Method::GET {
            let res = run_db(ctx.db, |db| db.list_bots()).await;
            return Some(match res {
                Ok(bots) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bots": bots }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.create_bot(&body)).await;
            return Some(match res {
                Ok(bot) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({ "bot": bot }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    match (method, sub) {
        (&Method::GET, "/status") => {
            let res = run_db(ctx.db, |db| {
                let bots = db.list_bots()?;
                let (estop, updated_at) = db.get_estop()?;
                Ok(json!({ "ok": true, "estop": estop, "updatedAt": updated_at, "botCount": bots.len() }))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/delegation/capabilities") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "capabilities": ["coding", "research", "browser_ops"] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/estop") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let enabled = body
                .get("enabled")
                .or_else(|| body.get("estop"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let res = run_db(ctx.db, move |db| db.set_estop(enabled)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/estop/release-challenge")
        | (&Method::POST, "/tickets/biometric-challenge") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "challenge": new_uuid(), "expiresInSeconds": 120 }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/templates") | (&Method::GET, "/role-packs") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "templates": [], "rolePacks": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/create-options") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "kinds": ["primary", "specialist", "ephemeral"], "autonomyLevels": [0, 1, 2, 3] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/templates/link/preview")
        | (&Method::POST, "/import/bundle/preview")
        | (&Method::POST, "/import/local/preview") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(msg) = check_opt_ssrf_url(&body, &["url", "link", "sourceUrl"]) {
                return Some(ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg));
            }
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "preview": body }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/hosts") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "hosts": [{ "hostId": "local", "kind": "local", "label": "Local", "state": "ready" }] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/hosts") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.upsert_exec_host(&body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/board") | (&Method::GET, "/library") | (&Method::GET, "/approvals") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "items": [], "approvals": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/provider-bindings") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "bindings": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/workflows")
        | (&Method::GET, "/watches")
        | (&Method::GET, "/rooms")
        | (&Method::GET, "/media-slots") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "items": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/rooms") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.upsert_p4_room(&body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/backups") => {
            let items = ctx
                .state
                .bot_backups
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "backups": items }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/backups") => {
            let backup = json!({ "backupId": new_uuid(), "ok": true });
            if let Ok(mut g) = ctx.state.bot_backups.lock() {
                g.push(backup.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &backup,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::POST, "/backups/restore")
        | (&Method::POST, "/draft")
        | (&Method::POST, "/packs/preview")
        | (&Method::POST, "/packs/install-approvals")
        | (&Method::POST, "/packs/commit")
        | (&Method::POST, "/tickets/issue")
        | (&Method::POST, "/tickets/dispatch")
        | (&Method::POST, "/workspace/scan")
        | (&Method::POST, "/watches")
        | (&Method::POST, "/media-slots") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        _ => {}
    }

    if let Some(binding_id) = sub.strip_prefix("/provider-bindings/")
        && *method == Method::PUT
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let bid = binding_id.to_string();
        let res = run_db(ctx.db, move |db| db.upsert_provider_binding(&bid, &body)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = sub.strip_prefix('/') {
        let mut parts = rest.splitn(2, '/');
        let bot_id = parts.next()?.to_string();
        let tail = parts.next();

        if let Some(t) = tail {
            return handle_bot_subroute(method, bot_id, t, ctx).await;
        }

        if *method == Method::GET {
            let res = run_db(ctx.db, move |db| db.get_bot(&bot_id)).await;
            return Some(match res {
                Ok(bot) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bot": bot }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.update_bot(&bot_id, &body)).await;
            return Some(match res {
                Ok(bot) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bot": bot }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::DELETE {
            let res = run_db(ctx.db, move |db| db.archive_bot(&bot_id)).await;
            return Some(match res {
                Ok(bot) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "bot": bot }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    None
}

async fn handle_bot_subroute(
    method: &Method,
    bot_id: String,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if tail == "runs" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| db.create_bot_run(&bot_id, &body)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "approvals" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let step_id = body
            .get("stepId")
            .or_else(|| body.get("actionId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if run_id.is_empty() || step_id.is_empty() {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "runId and stepId are required",
            ));
        }
        let action_class = body
            .get("actionClass")
            .and_then(Value::as_str)
            .unwrap_or("write_external")
            .to_string();
        let channel = body
            .get("channel")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let res = run_db(ctx.db, move |db| {
            db.create_bot_approval(
                &bot_id,
                &run_id,
                &step_id,
                &action_class,
                channel.as_deref(),
            )
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = tail.strip_prefix("approvals/")
        && let Some(aid) = rest.strip_suffix("/execute")
        && *method == Method::POST
    {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let decision = body
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("approve")
            .to_string();
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let step_id = body
            .get("stepId")
            .or_else(|| body.get("actionId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let channel = body
            .get("channel")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let approval_id = aid.to_string();
        let res = run_db(ctx.db, move |db| {
            db.consume_bot_approval_cas(ConsumeBotApprovalInput {
                bot_id: &bot_id,
                approval_id: &approval_id,
                decision: &decision,
                run_id: run_id.as_deref(),
                step_id: step_id.as_deref(),
                channel: channel.as_deref(),
                actor: "local-human",
            })
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "messages" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| db.upsert_bot_chat_turn(&bot_id, &body)).await;
        return Some(match res {
            Ok(v) => {
                let status = if v.get("duplicate").and_then(Value::as_bool) == Some(true) {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                };
                json_response_opts(status, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "pages" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| db.upsert_bot_page(&bot_id, &body)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "workflows" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| db.create_workflow_run(&bot_id, &body)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "genui" {
        if *method == Method::GET {
            let items: Vec<Value> = ctx
                .state
                .bot_genui
                .lock()
                .map(|m| {
                    m.iter()
                        .filter(|(k, _)| k.starts_with(&format!("{bot_id}:")))
                        .map(|(_, v)| v.clone())
                        .collect()
                })
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "blocks": items }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let block_id = body
                .get("blockId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            if let Some(obj) = body.as_object_mut() {
                obj.insert("blockId".to_string(), Value::String(block_id.clone()));
                obj.insert("botId".to_string(), Value::String(bot_id.clone()));
            }
            if let Ok(mut m) = ctx.state.bot_genui.lock() {
                m.insert(format!("{bot_id}:{block_id}"), body.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }

    if tail == "routines" && *method == Method::POST {
        let mut body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let rid = new_uuid();
        if let Some(obj) = body.as_object_mut() {
            obj.insert("routineId".to_string(), Value::String(rid.clone()));
            obj.insert("botId".to_string(), Value::String(bot_id.clone()));
        }
        if let Ok(mut m) = ctx.state.bot_routines.lock() {
            m.insert(format!("{bot_id}:{rid}"), body.clone());
        }
        return Some(json_response_opts(
            StatusCode::CREATED,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if *method == Method::GET
        && matches!(
            tail,
            "runs"
                | "pages"
                | "worktrees"
                | "skills"
                | "playbooks"
                | "messages"
                | "route-steps"
                | "library"
                | "walkthrough"
                | "workflows"
        )
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "botId": bot_id, "items": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if *method == Method::POST
        && (tail == "onboarding/first-chat/accept"
            || tail == "mcp-connectors"
            || tail == "browser/wall/resolve"
            || tail.ends_with("/approve-script")
            || tail.ends_with("/force-delete")
            || tail.ends_with("/revoke")
            || tail.ends_with("/submit")
            || tail.ends_with("/promote")
            || tail.ends_with("/run")
            || tail.ends_with("/preview"))
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "botId": bot_id }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}
