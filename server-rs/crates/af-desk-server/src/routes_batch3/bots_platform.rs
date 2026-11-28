use std::fs;

use af_desk_db::write::{new_uuid, now_millis, write_json_atomic};
use af_desk_db::write_bots::ConsumeBotApprovalInput;
use bytes::Bytes;
use http::header::CONTENT_SECURITY_POLICY;
use http::{HeaderName, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
use crate::routes_batch3::{Batch3Context, check_opt_ssrf_url};
use crate::routes_wave0::json_response_opts;

fn with_page_bundle_headers(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        http::HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    resp.headers_mut().insert(
        HeaderName::from_static("x-content-type-options"),
        http::HeaderValue::from_static("nosniff"),
    );
    resp
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/bots").unwrap_or("");
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);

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
                .get("active")
                .or_else(|| body.get("enabled"))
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
            let res = run_db(ctx.db, |db| db.list_exec_hosts()).await;
            return Some(match res {
                Ok(mut hosts) => {
                    if hosts.is_empty() {
                        hosts.push(json!({
                            "hostId": "local",
                            "kind": "local",
                            "label": "Local",
                            "state": "ready"
                        }));
                    }
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "hosts": hosts }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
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
        (&Method::GET, "/board") => {
            let res = run_db(ctx.db, |db| {
                let bots = db.list_bots()?;
                let approvals = db.list_bot_approvals(None)?;
                Ok(json!({ "items": bots, "bots": bots, "approvals": approvals }))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/library") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "items": [], "entries": [] }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/approvals") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let status_filter = q.get("status").filter(|s| !s.is_empty()).cloned();
            let res = run_db(ctx.db, move |db| {
                db.list_bot_approvals(bot_filter.as_deref())
            })
            .await;
            return Some(match res {
                Ok(list) => {
                    let filtered: Vec<Value> = match status_filter.as_deref() {
                        Some("all") | None => list,
                        Some(st) => list
                            .into_iter()
                            .filter(|a| a.get("status").and_then(Value::as_str) == Some(st))
                            .collect(),
                    };
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "cards": filtered, "approvals": filtered, "items": filtered }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/provider-bindings") => {
            let res = run_db(ctx.db, |db| db.list_provider_bindings()).await;
            return Some(match res {
                Ok(bindings) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bindings": bindings }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/workflows") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let status_filter = q.get("status").filter(|s| !s.is_empty()).cloned();
            let res = run_db(ctx.db, move |db| {
                db.list_workflow_runs(bot_filter.as_deref())
            })
            .await;
            return Some(match res {
                Ok(list) => {
                    let filtered: Vec<Value> = match status_filter.as_deref() {
                        Some(st) => list
                            .into_iter()
                            .filter(|w| w.get("status").and_then(Value::as_str) == Some(st))
                            .collect(),
                        None => list,
                    };
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "workflows": filtered, "items": filtered }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/watches") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let res = run_db(ctx.db, move |db| {
                db.list_bot_watch_cursors(bot_filter.as_deref())
            })
            .await;
            return Some(match res {
                Ok(watches) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "watches": watches, "items": watches }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/watches") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let is_toggle = body.get("action").and_then(Value::as_str) == Some("set_disabled");
            let res = run_db(ctx.db, move |db| db.upsert_bot_watch_cursor(&body)).await;
            return Some(match res {
                Ok(v) => {
                    let status = if is_toggle {
                        StatusCode::OK
                    } else {
                        StatusCode::CREATED
                    };
                    json_response_opts(status, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/rooms") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let res = run_db(ctx.db, |db| db.list_p4_rooms()).await;
            return Some(match res {
                Ok(rooms) => {
                    let filtered: Vec<Value> = match bot_filter.as_deref() {
                        Some(bid) => rooms
                            .into_iter()
                            .filter(|r| {
                                r.get("coordinatorBotId").and_then(Value::as_str) == Some(bid)
                                    || r.get("members")
                                        .and_then(Value::as_array)
                                        .is_some_and(|m| m.iter().any(|x| x.as_str() == Some(bid)))
                            })
                            .collect(),
                        None => rooms,
                    };
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "rooms": filtered, "items": filtered }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/media-slots") => {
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

    if let Some(wf_rest) = sub.strip_prefix("/workflows/") {
        if let Some(run_id) = wf_rest.strip_suffix("/steps")
            && !run_id.is_empty()
            && !run_id.contains('/')
            && *method == Method::GET
        {
            let rid = run_id.to_string();
            let res = run_db(ctx.db, move |db| db.list_workflow_steps(&rid)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(run_id) = wf_rest.strip_suffix("/cancel")
            && !run_id.is_empty()
            && !run_id.contains('/')
            && *method == Method::POST
        {
            let rid = run_id.to_string();
            let res = run_db(ctx.db, move |db| db.cancel_workflow_run(&rid)).await;
            return Some(match res {
                Ok(run) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "workflowRun": run }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        let segs: Vec<&str> = wf_rest.split('/').collect();
        if segs.len() == 4
            && segs[1] == "handoffs"
            && segs[3] == "complete"
            && *method == Method::POST
        {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let output = body.get("output").cloned().unwrap_or(body);
            let rid = segs[0].to_string();
            let hid = segs[2].to_string();
            let res = run_db(ctx.db, move |db| {
                db.complete_workflow_handoff(&rid, &hid, &output)
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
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
    let q = parse_query_map(ctx.raw_query);

    if tail == "runs" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_runs(&bid)).await;
            return Some(match res {
                Ok(runs) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "runs": runs, "items": runs }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.create_bot_run(&bot_id, &body)).await;
            return Some(match res {
                Ok(v) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "run": v,
                        "runId": v.get("runId").cloned().unwrap_or(Value::Null),
                        "botId": v.get("botId").cloned().unwrap_or(Value::Null),
                        "stepId": v.get("stepId").cloned().unwrap_or(Value::Null),
                        "domain": v.get("domain").cloned().unwrap_or(Value::Null),
                        "state": v.get("state").cloned().unwrap_or(Value::Null),
                        "policyEpoch": v.get("policyEpoch").cloned().unwrap_or(Value::Null),
                        "createdAt": v.get("createdAt").cloned().unwrap_or(Value::Null)
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "approvals" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_approvals(Some(&bid))).await;
            return Some(match res {
                Ok(approvals) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "botId": bot_id,
                        "cards": approvals,
                        "approvals": approvals,
                        "items": approvals
                    }),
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
        let expected_sha = body
            .get("expectedPayloadSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let expected_epoch = body.get("expectedPolicyEpoch").and_then(Value::as_i64);
        let approval_id = aid.to_string();
        let res = run_db(ctx.db, move |db| {
            db.consume_bot_approval_cas(ConsumeBotApprovalInput {
                bot_id: &bot_id,
                approval_id: &approval_id,
                decision: &decision,
                run_id: run_id.as_deref(),
                step_id: step_id.as_deref(),
                expected_payload_sha256: expected_sha.as_deref(),
                expected_policy_epoch: expected_epoch,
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

    if tail == "messages" {
        if *method == Method::GET {
            let conv_id = q.get("conversationId").filter(|s| !s.is_empty()).cloned();
            let conv_resp = conv_id.clone();
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_bot(&bid)?;
                db.list_bot_chat_messages(&bid, conv_id.as_deref())
            })
            .await;
            return Some(match res {
                Ok(messages) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "botId": bot_id,
                        "conversationId": conv_resp,
                        "messages": messages,
                        "items": messages
                    }),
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
    }

    if tail == "pages" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_pages(&bid)).await;
            return Some(match res {
                Ok(pages) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "pages": pages, "items": pages }),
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
            let body_for_bundle = body.clone();
            let res = run_db(ctx.db, move |db| db.upsert_bot_page(&bot_id, &body)).await;
            return Some(match res {
                Ok(v) => {
                    if let Some(pid) = v.get("pageId").and_then(Value::as_str) {
                        let rel = format!("pages/{pid}/bundle.json");
                        let _ = fs::create_dir_all(ctx.data_dir.join("pages"));
                        if let Ok(bundle_path) = resolve_contained_path(ctx.data_dir, &rel) {
                            let bundle = json!({
                                "pageId": pid,
                                "title": v.get("title").cloned().unwrap_or(Value::Null),
                                "sourceKind": v.get("sourceKind").cloned().unwrap_or(Value::Null),
                                "content": body_for_bundle.get("content").cloned().unwrap_or(Value::Null),
                                "blocks": body_for_bundle.get("blocks").cloned().unwrap_or_else(|| json!([])),
                                "cspHeader": "default-src 'none'; sandbox"
                            });
                            let _ = write_json_atomic(&bundle_path, &bundle);
                        }
                    }
                    json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(page_rest) = tail.strip_prefix("pages/") {
        if let Some(page_id) = page_rest.strip_suffix("/bundle")
            && !page_id.is_empty()
            && !page_id.contains('/')
            && *method == Method::GET
        {
            let bid = bot_id.clone();
            let pid = page_id.to_string();
            let res = run_db(ctx.db, move |db| db.get_bot_page(&bid, &pid)).await;
            let page = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if let Some(revoked_at) = page.get("revokedAt").and_then(Value::as_i64) {
                return Some(json_response_opts(
                    StatusCode::GONE,
                    &json!({
                        "error": {
                            "code": "page_revoked",
                            "message": "Page has been revoked",
                            "revokedAt": revoked_at
                        }
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Some(expires_at) = page.get("expiresAt").and_then(Value::as_i64)
                && now_millis() >= expires_at
            {
                return Some(json_response_opts(
                    StatusCode::GONE,
                    &json!({
                        "error": {
                            "code": "page_expired",
                            "message": "Page has expired",
                            "expiresAt": expires_at
                        }
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let bundle_rel = page.get("bundlePath").and_then(Value::as_str).unwrap_or("");
            let disk_bundle = if !bundle_rel.is_empty() {
                let candidate_rel = format!("{bundle_rel}/bundle.json");
                resolve_contained_path(ctx.data_dir, &candidate_rel)
                    .ok()
                    .and_then(|p| fs::read_to_string(p).ok())
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            } else {
                None
            };
            let bundle = disk_bundle.unwrap_or_else(|| {
                json!({
                    "pageId": page.get("pageId").cloned().unwrap_or(Value::Null),
                    "title": page.get("title").cloned().unwrap_or(Value::Null),
                    "sourceKind": page.get("sourceKind").cloned().unwrap_or(Value::Null),
                    "compiledSha256": page.get("compiledSha256").cloned().unwrap_or(Value::Null),
                    "cspHeader": "default-src 'none'; sandbox"
                })
            });
            return Some(with_page_bundle_headers(json_response_opts(
                StatusCode::OK,
                &json!({ "page": page, "bundle": bundle }),
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if let Some(page_id) = page_rest.strip_suffix("/revoke")
            && !page_id.is_empty()
            && !page_id.contains('/')
            && *method == Method::POST
        {
            let pid = page_id.to_string();
            let res = run_db(ctx.db, move |db| db.revoke_bot_page(&bot_id, &pid)).await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "worktrees" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_worktrees(&bid)).await;
        return Some(match res {
            Ok(worktrees) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "worktrees": worktrees, "items": worktrees }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(wt_rest) = tail.strip_prefix("worktrees/")
        && let Some(wt_id) = wt_rest.strip_suffix("/force-delete")
        && !wt_id.is_empty()
        && !wt_id.contains('/')
        && *method == Method::POST
    {
        let wid = wt_id.to_string();
        let res = run_db(ctx.db, move |db| {
            db.force_delete_bot_worktree(&bot_id, &wid)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_skills(&bid)).await;
        return Some(match res {
            Ok(skills) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "skills": skills, "items": skills }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "playbooks" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_playbooks(&bid)).await;
        return Some(match res {
            Ok(playbooks) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "playbooks": playbooks, "items": playbooks }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "route-steps" {
        if *method == Method::GET {
            let routine_key = q.get("routineKey").cloned();
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_bot(&bid)?;
                db.list_bot_route_steps(&bid)
            })
            .await;
            return Some(match res {
                Ok(steps) => {
                    let filtered: Vec<Value> = match routine_key.as_deref() {
                        Some(rk) => steps
                            .into_iter()
                            .filter(|s| s.get("routineKey").and_then(Value::as_str) == Some(rk))
                            .collect(),
                        None => steps,
                    };
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "botId": bot_id, "steps": filtered, "items": filtered }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::PUT {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let routine_key = body
                .get("routineKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let steps = match body.get("steps").and_then(Value::as_array) {
                Some(arr) => arr.clone(),
                None => match body.as_array() {
                    Some(arr) => arr.clone(),
                    None => {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_route_steps",
                            "steps array is required",
                        ));
                    }
                },
            };
            let bid = bot_id.clone();
            let rk_resp = routine_key.clone();
            let res = run_db(ctx.db, move |db| {
                db.replace_bot_route_steps(&bid, &routine_key, &steps)
            })
            .await;
            return Some(match res {
                Ok(updated) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "routineKey": rk_resp, "steps": updated }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "workflows" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_workflow_runs(Some(&bid))).await;
            return Some(match res {
                Ok(workflows) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "workflows": workflows, "items": workflows }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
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
    }

    if tail == "library" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            let pages = db.list_bot_pages(&bid)?;
            let skills = db.list_bot_skills(&bid)?;
            let playbooks = db.list_bot_playbooks(&bid)?;
            Ok((pages, skills, playbooks))
        })
        .await;
        return Some(match res {
            Ok((pages, skills, playbooks)) => {
                let mut entries = Vec::with_capacity(pages.len() + skills.len() + playbooks.len());
                entries.extend(pages);
                entries.extend(skills);
                entries.extend(playbooks);
                let total = entries.len();
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "entries": entries, "items": entries, "total": total }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "walkthrough" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "botId": bot_id, "completed": false, "steps": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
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
                obj.entry("status".to_string())
                    .or_insert_with(|| Value::String("open".to_string()));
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

    if let Some(genui_rest) = tail.strip_prefix("genui/") {
        if let Some(block_id) = genui_rest.strip_suffix("/submit")
            && !block_id.is_empty()
            && !block_id.contains('/')
            && *method == Method::POST
        {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let Some(values) = body.get("values").filter(|v| v.is_object()).cloned() else {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_genui_submit",
                    "Expected { values: { ... } }",
                ));
            };
            let key = format!("{bot_id}:{block_id}");
            let mut block = {
                let Ok(mut guard) = ctx.state.bot_genui.lock() else {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "state_lock_failed",
                        "Failed to acquire GenUI lock",
                    ));
                };
                let Some(entry) = guard.get_mut(&key) else {
                    return Some(ctx.err(
                        StatusCode::NOT_FOUND,
                        "block_not_found",
                        "GenUI block not found",
                    ));
                };
                let status = entry
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("open");
                if status == "submitted" || status == "submitting" {
                    return Some(ctx.err(
                        StatusCode::CONFLICT,
                        "block_already_submitted",
                        "GenUI block already submitted",
                    ));
                }
                if let Some(obj) = entry.as_object_mut() {
                    obj.insert(
                        "status".to_string(),
                        Value::String("submitting".to_string()),
                    );
                }
                entry.clone()
            };
            let bid = bot_id.clone();
            let blk_id = block_id.to_string();
            let run_id_opt = block
                .get("runId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                let (estop, _) = db.get_estop()?;
                if estop {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "estop_active",
                        message: "Form submission blocked while estop is active".to_string(),
                    });
                }
                let run_id = match run_id_opt {
                    Some(rid) if !rid.is_empty() => rid,
                    _ => {
                        let created = db.create_bot_run(&bid, &json!({ "domain": "custom" }))?;
                        created
                            .get("runId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    }
                };
                db.create_bot_approval(
                    &bid,
                    &run_id,
                    &format!("genui:{blk_id}"),
                    "write_external",
                    Some("desktop"),
                )
            })
            .await;
            return Some(match res {
                Ok(approval) => {
                    if let Some(obj) = block.as_object_mut() {
                        obj.insert("status".to_string(), Value::String("submitted".to_string()));
                        obj.insert("submittedValues".to_string(), values.clone());
                        obj.insert(
                            "approvalId".to_string(),
                            approval.get("approvalId").cloned().unwrap_or(Value::Null),
                        );
                    }
                    if let Ok(mut m) = ctx.state.bot_genui.lock() {
                        m.insert(key, block);
                    }
                    let aid = approval
                        .get("approvalId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    json_response_opts(
                        StatusCode::CREATED,
                        &json!({
                            "blockId": block_id,
                            "approvalId": aid,
                            "cardId": format!("apr:{aid}"),
                            "runId": approval.get("runId").cloned().unwrap_or(Value::Null),
                            "actionClass": "write_external",
                            "payloadSha256": approval.get("payloadSha256").cloned().unwrap_or(Value::Null),
                            "policyEpoch": approval.get("policyEpoch").cloned().unwrap_or(Value::Null),
                            "expiresAt": approval.get("expiresAt").cloned().unwrap_or(Value::Null),
                            "values": values
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => {
                    if let Ok(mut guard) = ctx.state.bot_genui.lock()
                        && let Some(entry) = guard.get_mut(&key)
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert("status".to_string(), Value::String("open".to_string()));
                    }
                    db_error_response(err, &b1)
                }
            });
        }
        if !genui_rest.is_empty() && !genui_rest.contains('/') && *method == Method::GET {
            let key = format!("{bot_id}:{genui_rest}");
            let found = ctx
                .state
                .bot_genui
                .lock()
                .ok()
                .and_then(|m| m.get(&key).cloned());
            return Some(match found {
                Some(block) => {
                    json_response_opts(StatusCode::OK, &block, ctx.csp_host, ctx.skip_csp)
                }
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "block_not_found",
                    "GenUI block not found",
                ),
            });
        }
    }

    if tail == "routines" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_routines(&bid)).await;
            return Some(match res {
                Ok(routines) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "routines": routines }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.create_bot_routine(&bid, &body)).await;
            return Some(match res {
                Ok(routine) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({ "routine": routine, "routineId": routine.get("routineId").cloned().unwrap_or(Value::Null), "botId": bot_id }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(routine_rest) = tail.strip_prefix("routines/") {
        if let Some(routine_id) = routine_rest.strip_suffix("/run")
            && !routine_id.is_empty()
            && !routine_id.contains('/')
            && *method == Method::POST
        {
            let rid = routine_id.to_string();
            let res = run_db(ctx.db, move |db| {
                db.create_bot_run(&bot_id, &json!({ "domain": "custom", "routineId": rid }))
            })
            .await;
            return Some(match res {
                Ok(run) => {
                    json_response_opts(StatusCode::CREATED, &run, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !routine_rest.is_empty() && !routine_rest.contains('/') {
            let rid = routine_rest.to_string();
            if *method == Method::PATCH {
                let body = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let res =
                    run_db(ctx.db, move |db| db.patch_bot_routine(&bot_id, &rid, &body)).await;
                return Some(match res {
                    Ok(routine) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "routine": routine }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if *method == Method::DELETE {
                let res = run_db(ctx.db, move |db| db.delete_bot_routine(&bot_id, &rid)).await;
                return Some(match res {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
        }
    }

    if *method == Method::POST && tail == "browser/wall/resolve" {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let action = body
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("continue")
            .to_string();
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.get_bot(&bid)).await;
        return Some(match res {
            Ok(_) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "botId": bot_id,
                    "action": action,
                    "runId": run_id,
                    "runState": null
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if *method == Method::POST && matches!(tail, "onboarding/first-chat/accept" | "mcp-connectors")
    {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.get_bot(&bid)).await;
        return Some(match res {
            Ok(_) => json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "botId": bot_id }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    None
}
