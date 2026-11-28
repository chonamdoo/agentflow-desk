use af_desk_db::write::new_uuid;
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
    if path == "/studios" || path.starts_with("/studios/") {
        return handle_studios(method, path, ctx);
    }
    if path == "/browser/dev-servers" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "devServers": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path.starts_with("/browser/")
        || (path.starts_with("/sessions/") && path.contains("/browser/"))
    {
        return handle_browser(method, path, ctx);
    }
    if path.starts_with("/voice") || path.starts_with("/speech") {
        return handle_voice(method, path, ctx);
    }
    if path.starts_with("/sessions/") && is_workbench_subpath(path) {
        return handle_workbench(method, path, ctx).await;
    }
    if path == "/utility/speech-summary" && *method == Method::POST {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "summary": "" }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path.starts_with("/harness-progress") || path.starts_with("/qa-evidence") {
        return handle_harness_qa_evidence(method, path, ctx);
    }
    if path.starts_with("/factory") || path.starts_with("/projects/") {
        return handle_factory(method, path, ctx).await;
    }
    None
}

fn is_workbench_subpath(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/sessions/") else {
        return false;
    };
    let Some((_, sub)) = rest.split_once('/') else {
        return false;
    };
    matches!(
        sub,
        "checkpoints" | "diff" | "restore" | "git/status" | "git/commit" | "git/push"
    )
}

fn handle_studios(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/studios").unwrap_or("");
    if sub.is_empty() || sub == "/" {
        if *method == Method::GET {
            let list: Vec<Value> = ctx
                .state
                .studios
                .lock()
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "studios": list }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let id = body
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            if let Some(obj) = body.as_object_mut() {
                obj.insert("id".to_string(), Value::String(id.clone()));
            }
            if let Ok(mut m) = ctx.state.studios.lock() {
                m.insert(id, body.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }
    if sub == "/recipes" {
        if *method == Method::GET {
            let recipes: Vec<Value> = ctx
                .state
                .recipes
                .lock()
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "recipes": recipes }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let id = body
                .get("recipeId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            if let Some(obj) = body.as_object_mut() {
                obj.insert("recipeId".to_string(), Value::String(id.clone()));
            }
            if let Ok(mut m) = ctx.state.recipes.lock() {
                m.insert(id, body.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }
    if *method == Method::GET && matches!(sub, "/backup/manifest" | "/vault") {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "items": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::POST
        && matches!(sub, "/recipes/import" | "/backup/verify" | "/bot/command")
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if let Some(rest) = sub.strip_prefix('/') {
        let mut parts = rest.splitn(2, '/');
        let studio_id = parts.next()?.to_string();
        let tail = parts.next();
        if tail.is_none() && *method == Method::GET {
            let found = ctx
                .state
                .studios
                .lock()
                .ok()
                .and_then(|m| m.get(&studio_id).cloned());
            return Some(match found {
                Some(s) => json_response_opts(StatusCode::OK, &s, ctx.csp_host, ctx.skip_csp),
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }
        if tail.is_none() && *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Ok(mut m) = ctx.state.studios.lock()
                && let Some(existing) = m.get_mut(&studio_id)
                && let (Some(dst), Some(src)) = (existing.as_object_mut(), body.as_object())
            {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
                return Some(json_response_opts(
                    StatusCode::OK,
                    existing,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            return Some(ctx.err(
                StatusCode::NOT_FOUND,
                "studio_not_found",
                "Studio not found",
            ));
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "studioId": studio_id }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    None
}

fn handle_browser(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::POST
        && (path.ends_with("/browser/navigate") || path.ends_with("/browser/open"))
    {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if let Err(msg) = check_opt_ssrf_url(&body, &["url", "targetUrl"]) {
            return Some(ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg));
        }
        let session_key = path.to_string();
        if let Ok(mut m) = ctx.state.browser_sessions.lock() {
            m.insert(session_key, body.clone());
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "state": body }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::GET && path.ends_with("/browser/tabs") {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "tabs": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::POST && path.ends_with("/browser/approvals") {
        let mut body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let aid = new_uuid();
        if let Some(obj) = body.as_object_mut() {
            obj.insert("approvalId".to_string(), Value::String(aid.clone()));
            obj.insert("status".to_string(), Value::String("pending".to_string()));
        }
        if let Ok(mut m) = ctx.state.browser_approvals.lock() {
            m.insert(aid, body.clone());
        }
        return Some(json_response_opts(
            StatusCode::CREATED,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    Some(json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn handle_voice(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::GET && (path == "/voice/voices" || path == "/voice/local") {
        let models: Vec<Value> = ctx
            .state
            .voice_models
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "voices": [], "models": models }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    Some(json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

async fn handle_workbench(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let rest = path.strip_prefix("/sessions/")?;
    let (sid, sub) = rest.split_once('/')?;
    let session_id = sid.to_string();
    let res = run_db(ctx.db, move |db| db.get_session(&session_id)).await;
    if let Err(err) = res {
        return Some(db_error_response(err, &b1));
    }
    match (method, sub) {
        (&Method::GET, "checkpoints") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "checkpoints": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::GET, "git/status") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "clean": true, "files": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::POST, "diff") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "diff": "" }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::POST, "restore" | "git/commit" | "git/push") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        _ => None,
    }
}

fn handle_harness_qa_evidence(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path.starts_with("/harness-progress") {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "runs": [], "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/qa-evidence" {
        if *method == Method::GET {
            let items: Vec<Value> = ctx
                .state
                .qa_evidence
                .lock()
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "items": items }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let id = new_uuid();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("id".to_string(), Value::String(id.clone()));
            }
            if let Ok(mut m) = ctx.state.qa_evidence.lock() {
                m.insert(id, body.clone());
            }
            return Some(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }
    None
}

async fn handle_factory(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if path == "/factory/kill-switch" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let active = body.get("active").and_then(Value::as_bool).unwrap_or(true);
        if let Ok(mut g) = ctx.state.global_kill_switch.lock() {
            *g = active;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "killSwitch": active }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let rest = path.strip_prefix("/projects/")?;
    let (pid, tail) = rest.split_once('/')?;
    let project_id = pid.to_string();
    match (method, tail) {
        (&Method::GET, "factory") => {
            let res = run_db(ctx.db, move |db| db.get_factory_project_state(&project_id)).await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::PUT, "autonomy")
        | (&Method::POST, "kill-switch")
        | (&Method::POST, "factory/resume")
        | (&Method::POST, "factory/tick")
        | (&Method::POST, "factory/scout") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let target_state = if tail == "kill-switch" {
                "stopped"
            } else {
                "running"
            };
            let res = run_db(ctx.db, move |db| {
                db.upsert_factory_loop_state(&project_id, target_state, &body)
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::GET, "vision") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "projectId": project_id, "vision": "" }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        (&Method::PUT, "vision") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            Some(json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "projectId": project_id, "vision": body }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "factory/admit") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let work_key = body
                .get("workKey")
                .and_then(Value::as_str)
                .unwrap_or("work")
                .to_string();
            let stage = body
                .get("stage")
                .and_then(Value::as_str)
                .unwrap_or("queued")
                .to_string();
            let res = run_db(ctx.db, move |db| {
                db.upsert_factory_item(&project_id, None, &stage, &work_key, &body)
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::GET, "factory/scorecard") => Some(json_response_opts(
            StatusCode::OK,
            &json!({ "projectId": project_id, "scorecard": {} }),
            ctx.csp_host,
            ctx.skip_csp,
        )),
        _ => {
            if let Some(lid) = tail.strip_prefix("factory/lessons/")
                && *method == Method::DELETE
            {
                let lesson_id = lid.to_string();
                let res = run_db(ctx.db, move |db| {
                    db.remove_factory_lesson(&project_id, &lesson_id)
                })
                .await;
                return Some(match res {
                    Ok(ok) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": ok }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            None
        }
    }
}
