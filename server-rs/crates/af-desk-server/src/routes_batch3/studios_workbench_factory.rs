use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use af_desk_db::write::{GlobalFactoryCommand, new_uuid, now_iso, sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http::{HeaderName, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::artifact_security::{safe_inline_content_type, with_sandboxed_artifact_headers};
use crate::routes_batch1::{db_error_response, parse_query_map, resolve_contained_path, run_db};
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
        return handle_harness_qa_evidence(method, path, ctx).await;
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

fn is_safe_route_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if id.len() > 128 || !first.is_ascii_alphanumeric() {
        return false;
    }
    !id.contains("..")
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

fn ensure_studios_loaded(ctx: &Batch3Context<'_>) {
    if ctx.state.studios_loaded.load(Ordering::Acquire) {
        return;
    }
    let studios_path = ctx.data_dir.join("studios.json");
    if let Ok(raw) = fs::read_to_string(&studios_path)
        && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
    {
        if let Some(obj) = parsed.get("studios").and_then(Value::as_object)
            && let Ok(mut map) = ctx.state.studios.lock()
            && map.is_empty()
        {
            for (k, v) in obj {
                map.insert(k.clone(), v.clone());
            }
        }
        if let Some(obj) = parsed.get("recipes").and_then(Value::as_object)
            && let Ok(mut map) = ctx.state.recipes.lock()
            && map.is_empty()
        {
            for (k, v) in obj {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    ctx.state.studios_loaded.store(true, Ordering::Release);
}

fn persist_studios(ctx: &Batch3Context<'_>) {
    let studios_val = ctx
        .state
        .studios
        .lock()
        .map(|m| {
            let mut obj = serde_json::Map::new();
            for (k, v) in m.iter() {
                obj.insert(k.clone(), v.clone());
            }
            Value::Object(obj)
        })
        .unwrap_or_else(|_| json!({}));
    let recipes_val = ctx
        .state
        .recipes
        .lock()
        .map(|m| {
            let mut obj = serde_json::Map::new();
            for (k, v) in m.iter() {
                obj.insert(k.clone(), v.clone());
            }
            Value::Object(obj)
        })
        .unwrap_or_else(|_| json!({}));
    let doc = json!({
        "studios": studios_val,
        "recipes": recipes_val
    });
    let _ = write_json_atomic(&ctx.data_dir.join("studios.json"), &doc);
}

fn handle_studios(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    ensure_studios_loaded(ctx);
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
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let now = now_iso();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("id".to_string(), Value::String(id.clone()));
                obj.entry("sessions".to_string())
                    .or_insert_with(|| json!([]));
                obj.entry("deliverables".to_string())
                    .or_insert_with(|| json!([]));
                obj.entry("createdAt".to_string())
                    .or_insert_with(|| Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            if let Ok(mut m) = ctx.state.studios.lock() {
                m.insert(id, body.clone());
            }
            persist_studios(ctx);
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
            let total = recipes.len();
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "recipes": recipes, "totalCount": total }),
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
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let now = now_iso();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("recipeId".to_string(), Value::String(id.clone()));
                obj.entry("createdAt".to_string())
                    .or_insert_with(|| Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            if let Ok(mut m) = ctx.state.recipes.lock() {
                m.insert(id, body.clone());
            }
            persist_studios(ctx);
            return Some(json_response_opts(
                StatusCode::CREATED,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }

    if sub == "/recipes/import" && *method == Method::POST {
        let mut body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let mut recipe = body.get("recipe").cloned().unwrap_or_else(|| body.clone());
        let id = recipe
            .get("recipeId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let now = now_iso();
        if let Some(obj) = recipe.as_object_mut() {
            obj.insert("recipeId".to_string(), Value::String(id.clone()));
            obj.insert("updatedAt".to_string(), Value::String(now));
        }
        if let Ok(mut m) = ctx.state.recipes.lock() {
            m.insert(id, recipe.clone());
        }
        persist_studios(ctx);
        let _ = body.take();
        return Some(json_response_opts(
            StatusCode::CREATED,
            &json!({ "recipe": recipe }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(recipe_rest) = sub.strip_prefix("/recipes/") {
        if let Some(recipe_id) = recipe_rest.strip_suffix("/export")
            && !recipe_id.is_empty()
            && !recipe_id.contains('/')
            && *method == Method::POST
        {
            let found = ctx
                .state
                .recipes
                .lock()
                .ok()
                .and_then(|m| m.get(recipe_id).cloned());
            let Some(recipe) = found else {
                return Some(ctx.err(
                    StatusCode::NOT_FOUND,
                    "recipe_not_found",
                    "Recipe not found",
                ));
            };
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "bundle": {
                        "version": 1,
                        "recipe": recipe,
                        "exportedAt": now_iso()
                    }
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if let Some(recipe_id) = recipe_rest.strip_suffix("/clone")
            && !recipe_id.is_empty()
            && !recipe_id.contains('/')
            && *method == Method::POST
        {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let found = ctx
                .state
                .recipes
                .lock()
                .ok()
                .and_then(|m| m.get(recipe_id).cloned());
            let Some(mut cloned) = found else {
                return Some(ctx.err(
                    StatusCode::NOT_FOUND,
                    "recipe_not_found",
                    "Recipe not found",
                ));
            };
            let new_id = new_uuid();
            let now = now_iso();
            if let Some(obj) = cloned.as_object_mut() {
                obj.insert("recipeId".to_string(), Value::String(new_id.clone()));
                obj.insert(
                    "clonedFrom".to_string(),
                    Value::String(recipe_id.to_string()),
                );
                if let Some(name) = body.get("name").and_then(Value::as_str) {
                    obj.insert("name".to_string(), Value::String(name.to_string()));
                }
                if let Some(title) = body.get("title").and_then(Value::as_str) {
                    obj.insert("title".to_string(), Value::String(title.to_string()));
                }
                obj.insert("createdAt".to_string(), Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            if let Ok(mut m) = ctx.state.recipes.lock() {
                m.insert(new_id, cloned.clone());
            }
            persist_studios(ctx);
            return Some(json_response_opts(
                StatusCode::CREATED,
                &json!({ "recipe": cloned }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if !recipe_rest.is_empty() && !recipe_rest.contains('/') && *method == Method::GET {
            let found = ctx
                .state
                .recipes
                .lock()
                .ok()
                .and_then(|m| m.get(recipe_rest).cloned());
            return Some(match found {
                Some(recipe) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "recipe": recipe }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "recipe_not_found",
                    "Recipe not found",
                ),
            });
        }
    }

    if *method == Method::GET && sub == "/backup/manifest" {
        let studios: Vec<Value> = ctx
            .state
            .studios
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "bundle": { "studios": studios, "generatedAt": now_iso() } }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::GET && sub == "/vault" {
        let deliverables: Vec<Value> = ctx
            .state
            .studios
            .lock()
            .map(|m| {
                m.values()
                    .flat_map(|s| {
                        s.get("deliverables")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total = deliverables.len();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "items": deliverables, "totalCount": total }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::POST && matches!(sub, "/backup/verify" | "/bot/command") {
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
            let updated = ctx.state.studios.lock().ok().and_then(|mut m| {
                let existing = m.get_mut(&studio_id)?;
                if let (Some(dst), Some(src)) = (existing.as_object_mut(), body.as_object()) {
                    for (k, v) in src {
                        if k != "id" {
                            dst.insert(k.clone(), v.clone());
                        }
                    }
                    dst.insert("updatedAt".to_string(), Value::String(now_iso()));
                }
                Some(existing.clone())
            });
            return Some(match updated {
                Some(s) => {
                    persist_studios(ctx);
                    json_response_opts(StatusCode::OK, &s, ctx.csp_host, ctx.skip_csp)
                }
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }

        if let Some(t) = tail {
            return handle_studio_subroute(method, &studio_id, t, ctx);
        }
    }
    None
}

fn handle_studio_subroute(
    method: &Method,
    studio_id: &str,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if tail == "sessions" {
        if *method == Method::GET {
            let sessions = ctx.state.studios.lock().ok().and_then(|m| {
                m.get(studio_id).map(|s| {
                    s.get("sessions")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
            });
            return Some(match sessions {
                Some(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "sessions": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let sid = body
                .get("id")
                .or_else(|| body.get("sessionId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let now = now_iso();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("id".to_string(), Value::String(sid));
                obj.insert("studioId".to_string(), Value::String(studio_id.to_string()));
                obj.entry("status".to_string())
                    .or_insert_with(|| Value::String("active".to_string()));
                obj.insert("createdAt".to_string(), Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            let created = ctx.state.studios.lock().ok().and_then(|mut m| {
                let studio = m.get_mut(studio_id)?;
                let obj = studio.as_object_mut()?;
                let sessions = obj
                    .entry("sessions".to_string())
                    .or_insert_with(|| json!([]))
                    .as_array_mut()?;
                sessions.push(body.clone());
                Some(body)
            });
            return Some(match created {
                Some(session) => {
                    persist_studios(ctx);
                    json_response_opts(
                        StatusCode::CREATED,
                        &json!({ "session": session }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }
    }

    if let Some(session_id) = tail.strip_prefix("sessions/")
        && !session_id.is_empty()
        && !session_id.contains('/')
        && *method == Method::PATCH
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let result = ctx.state.studios.lock().ok().and_then(|mut m| {
            let studio = m.get_mut(studio_id)?;
            let sessions = studio.get_mut("sessions")?.as_array_mut()?;
            let session = sessions
                .iter_mut()
                .find(|s| s.get("id").and_then(Value::as_str) == Some(session_id))?;
            if let (Some(dst), Some(src)) = (session.as_object_mut(), body.as_object()) {
                for (k, v) in src {
                    if k != "id" {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                dst.insert("updatedAt".to_string(), Value::String(now_iso()));
            }
            Some(session.clone())
        });
        return Some(match result {
            Some(session) => {
                persist_studios(ctx);
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "session": session }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            None => ctx.err(
                StatusCode::NOT_FOUND,
                "studio_session_not_found",
                "Studio or session not found",
            ),
        });
    }

    if tail == "deliverables" {
        if *method == Method::GET {
            let deliverables = ctx.state.studios.lock().ok().and_then(|m| {
                m.get(studio_id).map(|s| {
                    s.get("deliverables")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
            });
            return Some(match deliverables {
                Some(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "deliverables": list }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }
        if *method == Method::POST {
            let mut body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let aid = body
                .get("artifactId")
                .or_else(|| body.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let now = now_iso();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("artifactId".to_string(), Value::String(aid.clone()));
                obj.insert("id".to_string(), Value::String(aid));
                obj.insert("studioId".to_string(), Value::String(studio_id.to_string()));
                obj.entry("verificationStatus".to_string())
                    .or_insert_with(|| Value::String("pending".to_string()));
                obj.insert("createdAt".to_string(), Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            let created = ctx.state.studios.lock().ok().and_then(|mut m| {
                let studio = m.get_mut(studio_id)?;
                let obj = studio.as_object_mut()?;
                let list = obj
                    .entry("deliverables".to_string())
                    .or_insert_with(|| json!([]))
                    .as_array_mut()?;
                list.push(body.clone());
                Some(body)
            });
            return Some(match created {
                Some(deliverable) => {
                    persist_studios(ctx);
                    json_response_opts(
                        StatusCode::CREATED,
                        &json!({ "deliverable": deliverable }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                None => ctx.err(
                    StatusCode::NOT_FOUND,
                    "studio_not_found",
                    "Studio not found",
                ),
            });
        }
    }

    if let Some(deliv_rest) = tail.strip_prefix("deliverables/")
        && let Some(artifact_id) = deliv_rest.strip_suffix("/sign-off")
        && !artifact_id.is_empty()
        && !artifact_id.contains('/')
        && *method == Method::POST
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if body.get("confirmedHuman").and_then(Value::as_bool) != Some(true) {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "human_confirmation_required",
                "Explicit human confirmation (confirmedHuman: true) is required for sign-off",
            ));
        }
        let reviewer = body
            .get("reviewer")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("local-human")
            .to_string();
        let note = body
            .get("note")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let now = now_iso();
        let updated = ctx.state.studios.lock().ok().and_then(|mut m| {
            let studio = m.get_mut(studio_id)?;
            let deliverables = studio.get_mut("deliverables")?.as_array_mut()?;
            let deliv = deliverables.iter_mut().find(|d| {
                d.get("artifactId").and_then(Value::as_str) == Some(artifact_id)
                    || d.get("id").and_then(Value::as_str) == Some(artifact_id)
            })?;
            if let Some(obj) = deliv.as_object_mut() {
                obj.insert(
                    "verificationStatus".to_string(),
                    Value::String("signed_off".to_string()),
                );
                obj.insert(
                    "signOff".to_string(),
                    json!({
                        "signedOff": true,
                        "reviewer": reviewer,
                        "note": note,
                        "signedOffAt": now
                    }),
                );
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            Some(deliv.clone())
        });
        return Some(match updated {
            Some(deliverable) => {
                persist_studios(ctx);
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "deliverable": deliverable }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            None => ctx.err(
                StatusCode::NOT_FOUND,
                "deliverable_not_found",
                "Studio or deliverable not found",
            ),
        });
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
    None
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
    None
}

async fn run_git(workdir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = Command::new("git");
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args(args)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("Failed to spawn git: {e}"))
}

fn is_safe_git_ref(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.starts_with('-')
        && raw.chars().all(|c| !c.is_control() && !c.is_whitespace())
}

fn is_safe_repo_rel_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('-') || raw.contains('\0') {
        return false;
    }
    let p = Path::new(raw);
    !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn parse_git_status_output(raw: &str) -> (Option<String>, Vec<Value>) {
    let mut branch: Option<String> = None;
    let mut files = Vec::new();
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let head = rest.strip_prefix("No commits yet on ").unwrap_or(rest);
            let b = head.split("...").next().unwrap_or(head).trim();
            if !b.is_empty() {
                branch = Some(b.to_string());
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let index_status = line.as_bytes()[0] as char;
        let worktree_status = line.as_bytes()[1] as char;
        let path_part = line[3..].trim();
        let file_path = path_part
            .rsplit(" -> ")
            .next()
            .unwrap_or(path_part)
            .to_string();
        files.push(json!({
            "path": file_path,
            "index": index_status.to_string(),
            "workingTree": worktree_status.to_string(),
            "status": format!("{index_status}{worktree_status}")
        }));
    }
    (branch, files)
}

fn split_unified_diff_by_file(raw: &str) -> Vec<(String, String, &str)> {
    let mut chunks = Vec::new();
    let mut starts = Vec::new();
    let mut offset = 0usize;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    for (idx, start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(raw.len());
        let section = &raw[*start..end];
        let header = section.lines().next().unwrap_or("");
        let mut path = header
            .strip_prefix("diff --git ")
            .and_then(|rest| rest.rsplit_once(" b/"))
            .map(|(_, rhs)| rhs.trim_matches('"').to_string())
            .unwrap_or_default();
        for line in section.lines().skip(1).take(6) {
            if let Some(p) = line.strip_prefix("+++ b/") {
                path = p.trim_matches('"').to_string();
                break;
            }
            if let Some(p) = line.strip_prefix("--- a/")
                && path.is_empty()
            {
                path = p.trim_matches('"').to_string();
            }
            if let Some(p) = line.strip_prefix("rename to ") {
                path = p.trim_matches('"').to_string();
                break;
            }
        }
        let change = if section.contains("\nnew file mode ") {
            "add"
        } else if section.contains("\ndeleted file mode ") {
            "delete"
        } else if section.contains("\nrename from ") {
            "rename"
        } else {
            "modify"
        };
        chunks.push((path, section.to_string(), change));
    }
    chunks
}

fn parse_numstat_files(raw: &str, diff_text: &str) -> Vec<Value> {
    let patches = split_unified_diff_by_file(diff_text);
    let mut files = Vec::new();
    for line in raw.lines() {
        let mut cols = line.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let binary = add.trim() == "-" && del.trim() == "-";
        let clean_path = path
            .rsplit_once(" => ")
            .map(|(_, rhs)| rhs.trim_end_matches('}'))
            .unwrap_or(path);
        let matched = patches
            .iter()
            .find(|(p, _, _)| p == path || p == clean_path);
        let (patch, change) = match matched {
            Some((_, sec, ch)) => (sec.clone(), *ch),
            None => (String::new(), "modify"),
        };
        files.push(json!({
            "path": path,
            "change": change,
            "additions": add.parse::<u64>().unwrap_or(0),
            "deletions": del.parse::<u64>().unwrap_or(0),
            "binary": binary,
            "patch": patch
        }));
    }
    files
}

fn applied_diff_file(record: &Value) -> Option<Value> {
    if record["state"] != "applied" || record["patchTruncated"] == true {
        return None;
    }
    let change = match record["action"].as_str()? {
        "edit" => "modify",
        action @ ("add" | "delete" | "rename") => action,
        _ => return None,
    };
    let path = record["path"].as_str()?;
    let patch = record["patch"].as_str()?;
    let (mut additions, mut deletions) = (0usize, 0usize);
    let mut in_hunk = false;
    let mut binary = false;
    for line in patch.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        } else if line == "GIT binary patch" || line.starts_with("Binary files ") {
            binary = true;
            break;
        } else if line.starts_with('+') && (in_hunk || !line.starts_with("+++ ")) {
            additions += 1;
        } else if line.starts_with('-') && (in_hunk || !line.starts_with("--- ")) {
            deletions += 1;
        }
    }
    Some(json!({
        "path": path, "change": change, "patch": patch,
        "additions": additions, "deletions": deletions, "binary": binary,
    }))
}

async fn historical_diff(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    body: &Value,
) -> Response<Full<Bytes>> {
    let turn_id = if body["kind"] == "turn" {
        let Some(id) = body["turnId"].as_str().filter(|id| !id.is_empty()) else {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", "조회할 응답을 지정해 주세요.");
        };
        Some(id)
    } else {
        None
    };
    let sid = session_id.to_owned();
    let tid = turn_id.map(str::to_owned);
    let evidence = match run_db(ctx.db, move |db| db.historical_file_evidence(&sid, tid.as_deref())).await {
        Ok(Some(evidence)) => evidence,
        Ok(None) => {
            let (code, message) = if turn_id.is_some() {
                ("turn_file_evidence_unavailable", "이 응답에는 저장된 파일 기록이 없습니다.")
            } else {
                ("session_file_evidence_unavailable", "이 대화에는 저장된 파일 기록이 없습니다.")
            };
            return ctx.err(StatusCode::CONFLICT, code, message);
        }
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let files = evidence["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(applied_diff_file)
        .collect();
    let scope = match turn_id {
        Some(id) => json!({ "kind": "turn", "turnId": id }),
        None => json!({ "kind": "session" }),
    };
    let mut result = json!({ "scope": scope, "turns": [], "source": "recordedEvidence" });
    result["files"] = Value::Array(files);
    result["fileEvidence"] = evidence;
    json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
}

async fn handle_workbench(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let rest = path.strip_prefix("/sessions/")?;
    let (sid, sub) = rest.split_once('/')?;
    let diff_body = (sub == "diff" && *method == Method::POST).then(|| ctx.parse_json_or_empty());
    if let Some(Ok(body)) = &diff_body
        && matches!(body["kind"].as_str(), Some("turn" | "session"))
    {
        return Some(historical_diff(ctx, sid, body).await);
    }
    let session_id = sid.to_string();
    let session = match run_db(ctx.db, move |db| db.get_session(&session_id)).await {
        Ok(s) => s,
        Err(err) => return Some(db_error_response(err, &b1)),
    };
    let workdir = PathBuf::from(
        session
            .worktree_path
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&session.cwd),
    );

    if sub == "checkpoints" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "checkpoints": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if sub == "restore" && *method == Method::POST {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if !workdir.is_dir() {
        return Some(ctx.err(
            StatusCode::NOT_FOUND,
            "workdir_not_found",
            "Session working directory does not exist",
        ));
    }
    match run_git(&workdir, &["rev-parse", "--is-inside-work-tree"]).await {
        Ok(out) if out.status.success() => {}
        _ => {
            return Some(ctx.err(
                StatusCode::CONFLICT,
                "not_a_repo",
                "Session working directory is not a git repository",
            ));
        }
    }

    match (method, sub) {
        (&Method::GET, "git/status") => {
            let out = match run_git(&workdir, &["status", "--porcelain=v1", "-b"]).await {
                Ok(o) if o.status.success() => o,
                Ok(o) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "git_status_failed",
                        &String::from_utf8_lossy(&o.stderr),
                    ));
                }
                Err(msg) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "git_status_failed",
                        &msg,
                    ));
                }
            };
            let raw = String::from_utf8_lossy(&out.stdout);
            let (branch, files) = parse_git_status_output(&raw);
            Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "clean": files.is_empty(),
                    "branch": branch,
                    "baseBranch": session.base_branch,
                    "files": files
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "diff") => {
            let body = match diff_body? {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let from_ref = body
                .get("fromRef")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref r) = from_ref
                && !is_safe_git_ref(r)
            {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_git_ref",
                    "Invalid git reference",
                ));
            }
            let has_head = matches!(
                run_git(&workdir, &["rev-parse", "--verify", "HEAD"]).await,
                Ok(o) if o.status.success()
            );
            let target_ref = from_ref.or_else(|| has_head.then(|| "HEAD".to_string()));
            let diff_out = match target_ref.as_deref() {
                Some(r) => run_git(&workdir, &["diff", "--patch", "--no-color", r]).await,
                None => run_git(&workdir, &["diff", "--patch", "--no-color"]).await,
            };
            let diff_text = match diff_out {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
                Ok(o) => {
                    return Some(ctx.err(
                        StatusCode::CONFLICT,
                        "git_diff_failed",
                        &String::from_utf8_lossy(&o.stderr),
                    ));
                }
                Err(msg) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "git_diff_failed",
                        &msg,
                    ));
                }
            };
            let stat_out = match target_ref.as_deref() {
                Some(r) => run_git(&workdir, &["diff", "--numstat", r]).await,
                None => run_git(&workdir, &["diff", "--numstat"]).await,
            };
            let files = stat_out
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_numstat_files(&String::from_utf8_lossy(&o.stdout), &diff_text))
                .unwrap_or_default();
            let scope_resp = if body.get("kind").and_then(Value::as_str).is_some() {
                body
            } else {
                json!({ "kind": "uncommitted" })
            };
            Some(json_response_opts(
                StatusCode::OK,
                &json!({ "scope": scope_resp, "diff": diff_text, "files": files }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "git/commit") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let Some(message) = body
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Commit message is required",
                ));
            };
            let paths: Vec<String> = body
                .get("paths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            for p in &paths {
                if !is_safe_repo_rel_path(p) {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid repository path",
                    ));
                }
            }
            if !paths.is_empty() {
                let mut add_args: Vec<&str> = Vec::with_capacity(paths.len() + 2);
                add_args.push("add");
                add_args.push("--");
                for p in &paths {
                    add_args.push(p.as_str());
                }
                match run_git(&workdir, &add_args).await {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        return Some(ctx.err(
                            StatusCode::CONFLICT,
                            "git_commit_failed",
                            &String::from_utf8_lossy(&o.stderr),
                        ));
                    }
                    Err(msg) => {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "git_commit_failed",
                            &msg,
                        ));
                    }
                }
            } else if body.get("stageAll").and_then(Value::as_bool) != Some(false) {
                match run_git(&workdir, &["add", "-A"]).await {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        return Some(ctx.err(
                            StatusCode::CONFLICT,
                            "git_commit_failed",
                            &String::from_utf8_lossy(&o.stderr),
                        ));
                    }
                    Err(msg) => {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "git_commit_failed",
                            &msg,
                        ));
                    }
                }
            }
            match run_git(&workdir, &["commit", "-m", message]).await {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    let msg = String::from_utf8_lossy(&o.stderr);
                    let detail = if msg.trim().is_empty() {
                        String::from_utf8_lossy(&o.stdout).into_owned()
                    } else {
                        msg.into_owned()
                    };
                    return Some(ctx.err(StatusCode::CONFLICT, "git_commit_failed", &detail));
                }
                Err(msg) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "git_commit_failed",
                        &msg,
                    ));
                }
            }
            let sha = run_git(&workdir, &["rev-parse", "HEAD"])
                .await
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            Some(json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "sha": sha, "commitSha": sha, "message": message }),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "git/push") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let remote = body
                .get("remote")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("origin");
            if !is_safe_git_ref(remote) {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_git_ref",
                    "Invalid remote name",
                ));
            }
            let branch = body
                .get("branch")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(b) = branch
                && !is_safe_git_ref(b)
            {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_git_ref",
                    "Invalid branch name",
                ));
            }
            let force_with_lease = body
                .get("forceWithLease")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut args = vec!["push"];
            if force_with_lease {
                args.push("--force-with-lease");
            }
            args.push(remote);
            if let Some(b) = branch {
                args.push(b);
            }
            match run_git(&workdir, &args).await {
                Ok(o) if o.status.success() => Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "remote": remote, "branch": branch }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Ok(o) => Some(ctx.err(
                    StatusCode::BAD_GATEWAY,
                    "git_push_failed",
                    &String::from_utf8_lossy(&o.stderr),
                )),
                Err(msg) => {
                    Some(ctx.err(StatusCode::INTERNAL_SERVER_ERROR, "git_push_failed", &msg))
                }
            }
        }
        _ => None,
    }
}

fn qa_evidence_artifact_root(ctx: &Batch3Context<'_>) -> PathBuf {
    std::env::var("AFDESK_QA_ARTIFACT_ROOT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.data_dir.join("qa-evidence"))
}

async fn handle_harness_qa_evidence(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);

    if path == "/harness-progress" && *method == Method::GET {
        let project_filter = q.get("projectId").filter(|s| !s.is_empty()).cloned();
        let provider_filter = q.get("provider").filter(|s| !s.is_empty()).cloned();
        let res = run_db(ctx.db, |db| db.list_harness_progress()).await;
        return Some(match res {
            Ok(runs) => {
                let filtered: Vec<Value> = runs
                    .into_iter()
                    .filter(|r| {
                        let pid_ok = project_filter
                            .as_deref()
                            .is_none_or(|p| r.get("projectId").and_then(Value::as_str) == Some(p));
                        let prov_ok = provider_filter
                            .as_deref()
                            .is_none_or(|p| r.get("provider").and_then(Value::as_str) == Some(p));
                        pid_ok && prov_ok
                    })
                    .collect();
                let count = filtered.len();
                json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "schema": 1,
                        "generatedAt": now_iso(),
                        "runs": filtered,
                        "summary": { "managedRunCount": count },
                        "ok": true
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(run_id) = path.strip_prefix("/harness-progress/")
        && *method == Method::GET
    {
        if !is_safe_route_id(run_id) {
            return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", "Invalid runId"));
        }
        let rid = run_id.to_string();
        let res = run_db(ctx.db, move |db| db.get_harness_progress(&rid)).await;
        return Some(match res {
            Ok(snapshot) => {
                json_response_opts(StatusCode::OK, &snapshot, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/qa-evidence" {
        if *method == Method::GET {
            let pid = q.get("projectId").filter(|s| !s.is_empty()).cloned();
            let rid = q.get("runId").filter(|s| !s.is_empty()).cloned();
            let lyr = q.get("layer").filter(|s| !s.is_empty()).cloned();
            let res = run_db(ctx.db, move |db| {
                db.list_qa_evidence(pid.as_deref(), rid.as_deref(), lyr.as_deref())
            })
            .await;
            return Some(match res {
                Ok(items) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "items": items, "records": items }),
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
            let res = run_db(ctx.db, move |db| {
                db.create_qa_evidence(&body, "desktop_owner:local-human")
            })
            .await;
            return Some(match res {
                Ok(record) => {
                    json_response_opts(StatusCode::CREATED, &record, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = path.strip_prefix("/qa-evidence/") {
        if let Some(evidence_id) = rest.strip_suffix("/image")
            && *method == Method::GET
        {
            if !is_safe_route_id(evidence_id) {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Invalid evidenceId",
                ));
            }
            let artifact_id = q.get("artifactId").cloned();
            if let Some(ref aid) = artifact_id
                && !is_safe_route_id(aid)
            {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Invalid artifactId",
                ));
            }
            let eid = evidence_id.to_string();
            let record = match run_db(ctx.db, move |db| db.get_qa_evidence(&eid)).await {
                Ok(r) => r,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let artifacts = record
                .get("artifacts")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let chosen = artifacts.into_iter().find(|a| {
                let is_img = a
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .is_some_and(|m| m.starts_with("image/"));
                if !is_img {
                    return false;
                }
                match artifact_id.as_deref() {
                    Some(id) => a.get("artifactId").and_then(Value::as_str) == Some(id),
                    None => true,
                }
            });
            let Some(artifact) = chosen else {
                return Some(ctx.err(
                    StatusCode::NOT_FOUND,
                    "image_not_found",
                    "No such image artifact",
                ));
            };
            let rel_path = artifact
                .get("relativePath")
                .or_else(|| artifact.get("relPath"))
                .or_else(|| artifact.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if rel_path.is_empty() {
                return Some(ctx.err(
                    StatusCode::NOT_FOUND,
                    "image_not_found",
                    "Artifact path missing",
                ));
            }
            let root = qa_evidence_artifact_root(ctx);
            let target = match resolve_contained_path(&root, rel_path) {
                Ok(p) => p,
                Err((code, msg)) => {
                    let status = if code == "invalid_path" {
                        StatusCode::BAD_REQUEST
                    } else {
                        StatusCode::NOT_FOUND
                    };
                    return Some(ctx.err(status, code, &msg));
                }
            };
            let Ok(bytes) = fs::read(&target) else {
                return Some(ctx.err(
                    StatusCode::NOT_FOUND,
                    "image_not_found",
                    "Image file not found on disk",
                ));
            };
            let actual_sha = sha256_lower_hex(&bytes);
            if let Some(expected_sha) = artifact.get("sha256").and_then(Value::as_str)
                && !expected_sha.is_empty()
                && expected_sha != actual_sha
            {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "artifact_unverified",
                    "Image artifact SHA-256 mismatch",
                ));
            }
            let raw_mime = artifact
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or("application/octet-stream");
            let (content_type, inline) = safe_inline_content_type(raw_mime, &bytes);
            let disposition = if inline { "inline" } else { "attachment" };
            let resp = Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, content_type)
                .header(CONTENT_LENGTH, bytes.len().to_string())
                .header(CACHE_CONTROL, "private, no-store")
                .header(HeaderName::from_static("x-content-sha256"), actual_sha)
                .header(CONTENT_DISPOSITION, disposition)
                .body(Full::new(Bytes::from(bytes)))
                .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
            return Some(with_sandboxed_artifact_headers(resp));
        }

        if !rest.is_empty() && !rest.contains('/') && *method == Method::GET {
            if !is_safe_route_id(rest) {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Invalid evidenceId",
                ));
            }
            let eid = rest.to_string();
            let res = run_db(ctx.db, move |db| db.get_qa_evidence(&eid)).await;
            return Some(match res {
                Ok(record) => {
                    json_response_opts(StatusCode::OK, &record, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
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
    let q = parse_query_map(ctx.raw_query);

    if path == "/factory/kill-switch" && *method == Method::GET {
        let dir = ctx.data_dir.to_path_buf();
        return Some(match run_db(ctx.db, move |db| db.global_factory_state(&dir)).await {
            Ok(state) => json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if path == "/factory/kill-switch" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some(active) = body.get("active").and_then(Value::as_bool) else {
            return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", "Expected boolean active"));
        };
        if let Some(mode) = body.get("mode") {
            match mode.as_str() {
                Some("drain") if active => return Some(ctx.err(
                    StatusCode::BAD_REQUEST, "drain_per_project", "Only a project can drain",
                )),
                Some("now" | "drain") => {}
                _ => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", "Invalid kill-switch mode")),
            }
        }
        let command = if active {
            GlobalFactoryCommand::Stop
        } else {
            let Some(expected) = body.get("expectedRevision") else {
                return Some(ctx.err(StatusCode::CONFLICT, "factory_revision_required", "Read the global stop setting before releasing it"));
            };
            let Some(expected_revision) = expected.as_u64() else {
                return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", "Expected an unsigned integer expectedRevision"));
            };
            GlobalFactoryCommand::Resume { expected_revision }
        };
        let dir = ctx.data_dir.to_path_buf();
        let result = run_db(ctx.db, move |db| db.apply_global_factory_command(&dir, command)).await;
        return Some(match result {
            Ok(state) => json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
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
                let valid = body.as_object().is_some_and(|fields| {
                    fields.iter().all(|(key, value)| match key.as_str() {
                        "active" | "on" => value.as_bool() == Some(true),
                        "mode" => matches!(value.as_str(), Some("now" | "drain")),
                        "drainLimitMin" => {
                            body["mode"] == "drain"
                                && (value.is_null()
                                    || value.as_u64().is_some_and(|n| (1..=10_080).contains(&n)))
                        }
                        _ => false,
                    })
                });
                if !valid {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Invalid project stop command",
                    ));
                }
                if body["mode"] == "drain" {
                    return Some(ctx.err(
                        StatusCode::CONFLICT,
                        "drain_unavailable",
                        "This factory does not support draining",
                    ));
                }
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
            let item_id = body
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                db.upsert_factory_item(&project_id, item_id.as_deref(), &stage, &work_key, &body)
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::GET, "factory/scorecard") => {
            let days = q
                .get("days")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(30);
            let res = run_db(ctx.db, move |db| db.factory_scorecard(&project_id, days)).await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::POST, "factory/digest") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| {
                db.create_factory_digest(&project_id, &body)
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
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
            if let Some(item_rest) = tail.strip_prefix("factory/items/") {
                let mut segs = item_rest.splitn(2, '/');
                let item_id = segs.next()?.to_string();
                let action = segs.next();
                if action.is_none() && *method == Method::GET {
                    let res =
                        run_db(ctx.db, move |db| db.get_factory_item(&project_id, &item_id)).await;
                    return Some(match res {
                        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                if *method == Method::POST {
                    return handle_factory_item_action(project_id, item_id, action?, ctx).await;
                }
            }
            None
        }
    }
}

async fn handle_factory_item_action(
    project_id: String,
    item_id: String,
    action: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    match action {
        "retry" => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let mode = body
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("rereview")
                .to_string();
            let res = run_db(ctx.db, move |db| {
                let existing = db.get_factory_item(&project_id, &item_id)?;
                let prev_attempts = existing
                    .get("item")
                    .and_then(|i| i.get("attempts"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let next_stage = if mode == "rebuild" {
                    "queued"
                } else {
                    "reviewing"
                };
                db.update_factory_item_stage(
                    &project_id,
                    &item_id,
                    next_stage,
                    &json!({
                        "attempts": prev_attempts + 1,
                        "retryMode": mode
                    }),
                )
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        "dismiss" => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let reason = body
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("Dismissed by user")
                .to_string();
            let res = run_db(ctx.db, move |db| {
                db.update_factory_item_stage(
                    &project_id,
                    &item_id,
                    "rejected",
                    &json!({ "reason": reason }),
                )
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        "spec" => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let decision = body
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("approve")
                .to_string();
            if !matches!(decision.as_str(), "approve" | "changes_requested") {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "decision must be approve or changes_requested",
                ));
            }
            let feedback = body
                .get("feedback")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                let existing = db.get_factory_item(&project_id, &item_id)?;
                let stage = existing.get("stage").and_then(Value::as_str).unwrap_or("");
                let spec_state = existing
                    .get("item")
                    .and_then(|i| i.get("specApproval"))
                    .and_then(|s| s.get("state"))
                    .and_then(Value::as_str);
                if stage != "building" || matches!(spec_state, Some(st) if st != "pending") {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "spec_not_pending",
                        message: format!("Item {item_id} has no spec waiting for approval"),
                    });
                }
                let next_spec_state = if decision == "approve" {
                    "approved"
                } else {
                    "changes_requested"
                };
                db.update_factory_item_stage(
                    &project_id,
                    &item_id,
                    stage,
                    &json!({
                        "specApproval": {
                            "state": next_spec_state,
                            "decidedAt": now_iso(),
                            "by": "user",
                            "feedback": feedback
                        }
                    }),
                )
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        "spot-check" => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let outcome = body
                .get("state")
                .or_else(|| body.get("outcome"))
                .and_then(Value::as_str)
                .unwrap_or("looks_good")
                .to_string();
            if !matches!(outcome.as_str(), "looks_good" | "problem") {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "spot-check state must be looks_good or problem",
                ));
            }
            let note = body
                .get("note")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                let existing = db.get_factory_item(&project_id, &item_id)?;
                let stage = existing
                    .get("stage")
                    .and_then(Value::as_str)
                    .unwrap_or("merged")
                    .to_string();
                let spot = json!({
                    "state": outcome,
                    "note": note,
                    "checkedAt": now_iso()
                });
                let updated = db.update_factory_item_stage(
                    &project_id,
                    &item_id,
                    &stage,
                    &json!({ "spotCheck": spot }),
                )?;
                Ok(json!({ "item": updated, "spotCheck": spot }))
            })
            .await;
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            })
        }
        _ => None,
    }
}
