use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use af_desk_db::DbError;
use af_desk_db::write::{new_uuid, now_iso, sha256_lower_hex, write_json_atomic};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http::{HeaderMap, HeaderName, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::approved_recall::RecallProjectScope;
use crate::artifact_security::{safe_inline_content_type, with_sandboxed_artifact_headers};
use crate::batch1_context::db_error_response;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::qa_evidence_contract::{
    QaArtifactRef, QaEvidenceListQuery, SegmentId, is_legacy_evidence_alias, legacy_evidence_alias,
    parse_qa_evidence_list_query, parse_qa_evidence_submission, qa_evidence_list_response,
    qa_evidence_record_from_submission, read_stored_qa_evidence, wire_name,
};
use crate::routes_batch3::recall_scope_for_request;
use crate::routes_wave0::json_response_opts;
use crate::worktree_retirement::resolve_git_path;

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    handle_with_headers(method, path, None, ctx).await
}

pub async fn handle_with_headers(
    method: &Method,
    path: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/studios" || path.starts_with("/studios/") {
        return handle_studios(method, path, ctx);
    }
    if path.starts_with("/sessions/") && is_workbench_subpath(path) {
        return handle_workbench(method, path, ctx).await;
    }
    if path.starts_with("/harness-progress") || path.starts_with("/qa-evidence") {
        return handle_harness_qa_evidence(method, path, ctx).await;
    }
    if path.starts_with("/factory") || path.starts_with("/projects/") {
        let factory = crate::factory::FactoryRouteContext {
            request: ctx.route_request(),
            state: ctx.state.as_ref(),
        };
        let resp = crate::factory::handle_with_headers(method, path, headers, &factory).await;
        if let Some(ref r) = resp
            && r.status().is_success()
            && !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        {
            crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        if let Some(target) = factory_tracked_setting_target(method, path)
            && let Some(ref r) = resp
            && r.status().is_success()
        {
            let data_dir = ctx.data_dir.to_path_buf();
            if let Err(err) = run_db(ctx.db, move |db| {
                match target {
                    Some(mut storage_id) => {
                        match crate::features::read_api::registry::Registry::aliases(db) {
                            Ok(aliases) => aliases.storage_id(&mut storage_id),
                            Err(err) => {
                                eprintln!(
                                    "skill evaluation settings invalidation failed (aliases): {err}"
                                );
                            }
                        }
                        crate::skill_evaluation::retire_cli_after_tracked_write(
                            &data_dir,
                            db,
                            &storage_id,
                        );
                    }
                    None => {
                        crate::skill_evaluation::retire_all_cli_after_tracked_write(&data_dir, db);
                    }
                }
                Ok(())
            })
            .await
            {
                eprintln!("skill evaluation settings invalidation failed ({err})");
            }
        }
        return resp;
    }
    None
}

fn factory_tracked_setting_target(method: &Method, path: &str) -> Option<Option<String>> {
    if *method == Method::POST && path == "/factory/kill-switch" {
        return Some(None);
    }
    let (raw_pid, sub) = path.strip_prefix("/projects/")?.split_once('/')?;
    if raw_pid.is_empty() {
        return None;
    }
    matches!(
        (method, sub),
        (&Method::PUT, "autonomy")
            | (&Method::POST, "kill-switch")
            | (&Method::POST, "factory/resume")
    )
    .then(|| Some(crate::auth::percent_decode(raw_pid)))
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

fn normalize_studio_session(session: &mut Value) {
    if let Some(obj) = session.as_object_mut()
        && matches!(
            obj.get("status").and_then(Value::as_str),
            Some("running" | "active")
        )
    {
        obj.insert(
            "status".to_string(),
            Value::String("not_executed".to_string()),
        );
    }
}

fn normalize_studio_sessions(studio: &mut Value) {
    if let Some(sessions) = studio.get_mut("sessions").and_then(Value::as_array_mut) {
        for session in sessions {
            normalize_studio_session(session);
        }
    }
}

pub(crate) fn ensure_studios_loaded(ctx: &Batch3Context<'_>) {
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
                let mut studio = v.clone();
                normalize_studio_sessions(&mut studio);
                map.insert(k.clone(), studio);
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

pub(crate) fn persist_studios(ctx: &Batch3Context<'_>) {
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
            normalize_studio_sessions(&mut body);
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
                normalize_studio_sessions(existing);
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
                    .or_insert_with(|| Value::String("not_executed".to_string()));
                obj.insert("createdAt".to_string(), Value::String(now.clone()));
                obj.insert("updatedAt".to_string(), Value::String(now));
            }
            normalize_studio_session(&mut body);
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
            normalize_studio_session(session);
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

const GIT_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const GIT_COMMIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const GIT_PUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const GIT_TIMEOUT_GRACE: std::time::Duration = std::time::Duration::from_secs(2);
const MAX_CONFLICT_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const CONFLICT_BINARY_PROBE_BYTES: usize = 8_000;
const MAX_CONFLICT_REPORTED_FILES: usize = 10;

fn git_subcommand_label<'a>(args: &'a [&'a str]) -> &'a str {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if matches!(
            arg,
            "-c" | "-C"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--exec-path"
                | "--config-env"
        ) {
            let _ = iter.next();
            continue;
        }
        if arg == "--" {
            break;
        }
        if arg.starts_with('-') {
            continue;
        }
        return arg;
    }
    "command"
}

async fn reap_git_child_on_timeout(child: &mut tokio::process::Child, saved_pgid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pgid) = child.id().or(saved_pgid) {
        crate::process_group::reap_held_process_group(child, pgid, GIT_TIMEOUT_GRACE).await;
        return;
    }
    #[cfg(not(unix))]
    let _ = saved_pgid;
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn run_git_with_timeout_and_stdin(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    disable_optional_locks: bool,
    timeout: std::time::Duration,
    stdin_bytes: Option<Vec<u8>>,
) -> Result<std::process::Output, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    if disable_optional_locks {
        cmd.env("GIT_OPTIONAL_LOCKS", "0");
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args)
        .current_dir(workdir)
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    let child_pid = child.id();
    let writer_guard = match (stdin_bytes, child.stdin.take()) {
        (Some(payload), Some(mut pipe)) => AbortOnDrop(Some(tokio::spawn(async move {
            let _ = pipe.write_all(&payload).await;
            let _ = pipe.shutdown().await;
        }))),
        _ => AbortOnDrop(None),
    };
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let wait_and_read = async {
        let read_stdout = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stdout {
                pipe.read_to_end(&mut buf).await?;
            }
            Ok::<Vec<u8>, std::io::Error>(buf)
        };
        let read_stderr = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stderr {
                pipe.read_to_end(&mut buf).await?;
            }
            Ok::<Vec<u8>, std::io::Error>(buf)
        };
        let (status, out_buf, err_buf) = tokio::try_join!(child.wait(), read_stdout, read_stderr)?;
        Ok::<std::process::Output, std::io::Error>(std::process::Output {
            status,
            stdout: out_buf,
            stderr: err_buf,
        })
    };
    match tokio::time::timeout(timeout, wait_and_read).await {
        Ok(Ok(output)) => {
            drop(writer_guard);
            Ok(output)
        }
        Ok(Err(e)) => {
            drop(writer_guard);
            Err(format!("Failed running git: {e}"))
        }
        Err(_) => {
            drop(writer_guard);
            drop(stdout);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err(format!(
                "git {} timed out after {}s",
                git_subcommand_label(args),
                timeout.as_secs()
            ))
        }
    }
}

async fn run_git_with_timeout(
    workdir: &Path,
    args: &[&str],
    disable_optional_locks: bool,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    run_git_with_timeout_and_stdin(workdir, args, &[], disable_optional_locks, timeout, None).await
}

async fn run_git(workdir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    run_git_with_timeout(workdir, args, false, GIT_COMMAND_TIMEOUT).await
}

struct CappedGitOutput {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

const MAX_GIT_STDERR_BYTES: usize = 64 * 1024;
const MAX_COMPARE_DIFF_BYTES: usize = 2 * 1024 * 1024;
const MAX_COMPARE_NUMSTAT_BYTES: usize = 256 * 1024;

async fn read_pipe_capped<R: tokio::io::AsyncRead + Unpin>(
    pipe: &mut R,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), std::io::Error> {
    use tokio::io::AsyncReadExt;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let remaining = max_bytes.saturating_add(1).saturating_sub(buf.len());
        if remaining == 0 {
            return Ok((buf, true));
        }
        let to_read = remaining.min(chunk.len());
        let n = pipe.read(&mut chunk[..to_read]).await?;
        if n == 0 {
            return Ok((buf, false));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > max_bytes {
            buf.truncate(max_bytes);
            return Ok((buf, true));
        }
    }
}

async fn run_git_readonly_capped(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    max_stdout_bytes: usize,
) -> Result<CappedGitOutput, String> {
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    let child_pid = child.id();
    let mut stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut stderr_guard = AbortOnDrop(Some(tokio::spawn(async move {
        if let Some(mut pipe) = stderr {
            read_pipe_capped(&mut pipe, MAX_GIT_STDERR_BYTES)
                .await
                .map(|(b, _)| b)
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    })));
    let wait_and_read = async {
        let (out_buf, stdout_truncated) = if let Some(ref mut pipe) = stdout {
            read_pipe_capped(pipe, max_stdout_bytes).await?
        } else {
            (Vec::new(), false)
        };
        drop(stdout.take());
        let success = if stdout_truncated {
            reap_git_child_on_timeout(&mut child, child_pid).await;
            true
        } else {
            child.wait().await?.success()
        };
        let err_buf = match stderr_guard.0.take() {
            Some(handle) => handle.await.unwrap_or_default(),
            None => Vec::new(),
        };
        Ok::<CappedGitOutput, std::io::Error>(CappedGitOutput {
            success,
            stdout: out_buf,
            stderr: err_buf,
            truncated: stdout_truncated,
        })
    };
    match tokio::time::timeout(GIT_COMMAND_TIMEOUT, wait_and_read).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(e)) => {
            drop(stderr_guard);
            Err(format!("Failed running git: {e}"))
        }
        Err(_) => {
            drop(stderr_guard);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err(format!(
                "git {} timed out after {}s",
                git_subcommand_label(args),
                GIT_COMMAND_TIMEOUT.as_secs()
            ))
        }
    }
}

fn truncate_to_line_boundary(text: &mut String) {
    if let Some(pos) = text.rfind('\n') {
        text.truncate(pos + 1);
    }
}

async fn run_git_readonly(workdir: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    run_git_with_timeout(workdir, args, true, GIT_COMMAND_TIMEOUT).await
}

const MAX_BOUNDED_GIT_STDERR_BYTES: usize = 64 * 1024;
const MAX_COMPARE_RECONCILE_FILES: usize = 200;

enum BoundedPipeErr {
    Oversized,
    Io(std::io::Error),
}

async fn run_git_readonly_bounded_stdout(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    max_stdout_bytes: usize,
) -> Result<Option<std::process::Output>, String> {
    use tokio::io::AsyncReadExt;

    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    let child_pid = child.id();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let read_all = async {
        let read_out = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stdout {
                let mut chunk = [0u8; 8192];
                loop {
                    let n = pipe.read(&mut chunk).await.map_err(BoundedPipeErr::Io)?;
                    if n == 0 {
                        break;
                    }
                    if buf.len().saturating_add(n) > max_stdout_bytes {
                        return Err(BoundedPipeErr::Oversized);
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
            }
            Ok::<Vec<u8>, BoundedPipeErr>(buf)
        };
        let read_err = async {
            let mut buf = Vec::new();
            if let Some(ref mut pipe) = stderr {
                let mut chunk = [0u8; 4096];
                loop {
                    let n = pipe.read(&mut chunk).await.map_err(BoundedPipeErr::Io)?;
                    if n == 0 {
                        break;
                    }
                    let room = MAX_BOUNDED_GIT_STDERR_BYTES.saturating_sub(buf.len());
                    if room > 0 {
                        buf.extend_from_slice(&chunk[..n.min(room)]);
                    }
                }
            }
            Ok::<Vec<u8>, BoundedPipeErr>(buf)
        };
        let (out_buf, err_buf) = tokio::try_join!(read_out, read_err)?;
        let status = child.wait().await.map_err(BoundedPipeErr::Io)?;
        Ok::<std::process::Output, BoundedPipeErr>(std::process::Output {
            status,
            stdout: out_buf,
            stderr: err_buf,
        })
    };
    match tokio::time::timeout(GIT_COMMAND_TIMEOUT, read_all).await {
        Ok(Ok(output)) => Ok(Some(output)),
        Ok(Err(BoundedPipeErr::Oversized)) => {
            drop(stdout);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Ok(None)
        }
        Ok(Err(BoundedPipeErr::Io(e))) => {
            drop(stdout);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err(format!("Failed running git: {e}"))
        }
        Err(_) => {
            drop(stdout);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err(format!(
                "git {} timed out after {}s",
                git_subcommand_label(args),
                GIT_COMMAND_TIMEOUT.as_secs()
            ))
        }
    }
}

enum BlobReadOutcome {
    Bytes(Vec<u8>),
    Oversized,
    Failed,
}

#[cfg(test)]
async fn git_show_blob_bytes(
    workdir: &Path,
    blob_oid: &str,
    expected_size: Option<u64>,
) -> BlobReadOutcome {
    if expected_size.is_some_and(|size| size > MAX_UNTRACKED_DIFF_FILE_BYTES as u64) {
        return BlobReadOutcome::Oversized;
    }
    if !crate::git_checkpoint::is_valid_oid(blob_oid) {
        return BlobReadOutcome::Failed;
    }
    match run_git_readonly_bounded_stdout(
        workdir,
        &["cat-file", "blob", blob_oid],
        &[],
        MAX_UNTRACKED_DIFF_FILE_BYTES,
    )
    .await
    {
        Ok(Some(out)) if out.status.success() => BlobReadOutcome::Bytes(out.stdout),
        Ok(None) => BlobReadOutcome::Oversized,
        _ => BlobReadOutcome::Failed,
    }
}

async fn git_show_blob_bytes_pinned(
    boundary: &PinnedGitBoundary,
    blob_oid: &str,
    expected_size: Option<u64>,
) -> Result<BlobReadOutcome, PinnedGitError> {
    if expected_size.is_some_and(|size| size > MAX_UNTRACKED_DIFF_FILE_BYTES as u64) {
        return Ok(BlobReadOutcome::Oversized);
    }
    if !crate::git_checkpoint::is_valid_oid(blob_oid) {
        return Ok(BlobReadOutcome::Failed);
    }
    match boundary
        .run_readonly_bounded_stdout(
            &["cat-file", "blob", blob_oid],
            MAX_UNTRACKED_DIFF_FILE_BYTES,
        )
        .await
    {
        Ok(Some(out)) if out.status.success() => Ok(BlobReadOutcome::Bytes(out.stdout)),
        Ok(None) => Ok(BlobReadOutcome::Oversized),
        Ok(Some(_)) => Ok(BlobReadOutcome::Failed),
        Err(err @ PinnedGitError::Changed(_)) => Err(err),
        Err(PinnedGitError::CommandFailed(_)) => Ok(BlobReadOutcome::Failed),
    }
}

async fn git_hash_blob_bytes_pinned(
    boundary: &PinnedGitBoundary,
    bytes: Vec<u8>,
) -> Result<Option<String>, PinnedGitError> {
    match boundary.run_stdin(&["hash-object", "--stdin"], bytes).await {
        Ok(out) if out.status.success() => {
            let Ok(text) = String::from_utf8(out.stdout) else {
                return Ok(None);
            };
            let oid = text.trim().to_string();
            Ok(crate::git_checkpoint::is_valid_oid(&oid).then_some(oid))
        }
        Ok(_) => Ok(None),
        Err(err @ PinnedGitError::Changed(_)) => Err(err),
        Err(PinnedGitError::CommandFailed(_)) => Ok(None),
    }
}

fn open_regular_under_root_no_follow(
    root: &af_skill_bundle::fs_no_follow::PinnedDirHandle,
    rel_path: &str,
) -> Option<(fs::File, fs::Metadata)> {
    if !is_safe_repo_rel_path(rel_path) {
        return None;
    }
    let mut segments = Vec::new();
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() {
                    return None;
                }
                segments.push(s);
            }
            _ => return None,
        }
    }
    if segments.is_empty() {
        return None;
    }
    root.traverse_and_open_regular_file_no_follow(&segments, |_, _| Ok(()))
        .ok()
}

#[derive(Clone, Copy)]
enum MarkerState {
    Idle,
    SawStart,
    SawSeparator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StreamScanResult {
    is_binary: bool,
    has_conflict_markers: bool,
}

struct ConflictStreamScanner {
    probed_bytes: usize,
    is_binary: bool,
    has_conflict_markers: bool,
    state: MarkerState,
    line_prefix: [u8; 9],
    line_len: usize,
}

impl ConflictStreamScanner {
    fn new() -> Self {
        Self {
            probed_bytes: 0,
            is_binary: false,
            has_conflict_markers: false,
            state: MarkerState::Idle,
            line_prefix: [0u8; 9],
            line_len: 0,
        }
    }

    fn can_stop_early(&self) -> bool {
        self.is_binary
            || (self.probed_bytes >= CONFLICT_BINARY_PROBE_BYTES && self.has_conflict_markers)
    }

    fn push(&mut self, chunk: &[u8]) {
        if self.is_binary || chunk.is_empty() {
            return;
        }
        if self.probed_bytes < CONFLICT_BINARY_PROBE_BYTES {
            let probe_len = (CONFLICT_BINARY_PROBE_BYTES - self.probed_bytes).min(chunk.len());
            if chunk[..probe_len].contains(&0) {
                self.is_binary = true;
                self.has_conflict_markers = false;
                self.probed_bytes += probe_len;
                return;
            }
            self.probed_bytes += probe_len;
        }
        if self.has_conflict_markers {
            return;
        }
        let mut rest = chunk;
        while let Some(nl_pos) = rest.iter().position(|&b| b == b'\n') {
            self.push_line_bytes(&rest[..nl_pos]);
            self.finish_line();
            if self.has_conflict_markers {
                return;
            }
            rest = &rest[nl_pos + 1..];
        }
        self.push_line_bytes(rest);
    }

    fn push_line_bytes(&mut self, bytes: &[u8]) {
        if self.line_len < self.line_prefix.len() {
            let copy_len = (self.line_prefix.len() - self.line_len).min(bytes.len());
            self.line_prefix[self.line_len..self.line_len + copy_len]
                .copy_from_slice(&bytes[..copy_len]);
            self.line_len += copy_len;
        }
    }

    fn finish_line(&mut self) {
        match self.state {
            MarkerState::Idle => {
                if self.line_len >= 8 && &self.line_prefix[..8] == b"<<<<<<< " {
                    self.state = MarkerState::SawStart;
                }
            }
            MarkerState::SawStart => {
                if (self.line_len == 7 && &self.line_prefix[..7] == b"=======")
                    || (self.line_len == 8 && &self.line_prefix[..8] == b"=======\r")
                {
                    self.state = MarkerState::SawSeparator;
                }
            }
            MarkerState::SawSeparator => {
                if self.line_len >= 8 && &self.line_prefix[..8] == b">>>>>>> " {
                    self.has_conflict_markers = true;
                }
            }
        }
        self.line_len = 0;
    }

    fn finish(mut self) -> StreamScanResult {
        if !self.is_binary && self.line_len > 0 {
            self.finish_line();
        }
        StreamScanResult {
            is_binary: self.is_binary,
            has_conflict_markers: !self.is_binary && self.has_conflict_markers,
        }
    }
}

fn normalize_git_repo_rel_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        return None;
    }
    let mut parts = Vec::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => {
                parts.push(seg.to_str()?);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn join_repo_rel_path(prefix: &Path, rel: &str) -> Option<String> {
    let norm = normalize_git_repo_rel_path(rel)?;
    if prefix.as_os_str().is_empty() {
        return Some(norm);
    }
    let joined = prefix.join(norm);
    normalize_git_repo_rel_path(joined.to_str()?)
}

enum WorktreeEntryKind {
    RegularFile,
    Missing,
    Symlink,
    Other,
}

fn inspect_worktree_entry(repo_root: &Path, rel_path: &str) -> (WorktreeEntryKind, PathBuf) {
    let Some(norm) = normalize_git_repo_rel_path(rel_path) else {
        return (WorktreeEntryKind::Other, PathBuf::new());
    };
    let mut current = repo_root.to_path_buf();
    let mut has_normal = false;
    for comp in Path::new(&norm).components() {
        if let Component::Normal(seg) = comp {
            has_normal = true;
            current.push(seg);
            let Ok(meta) = fs::symlink_metadata(&current) else {
                return (WorktreeEntryKind::Missing, current);
            };
            if meta.file_type().is_symlink() {
                return (WorktreeEntryKind::Symlink, current);
            }
        }
    }
    if !has_normal {
        return (WorktreeEntryKind::Other, current);
    }
    let Ok(meta) = fs::symlink_metadata(&current) else {
        return (WorktreeEntryKind::Missing, current);
    };
    if meta.file_type().is_symlink() {
        (WorktreeEntryKind::Symlink, current)
    } else if meta.file_type().is_file() {
        (WorktreeEntryKind::RegularFile, current)
    } else {
        (WorktreeEntryKind::Other, current)
    }
}

fn read_retry_eintr(file: &mut fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match std::io::Read::read(file, buf) {
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            other => return other,
        }
    }
}

fn scan_worktree_regular_file(repo_root: &Path, rel_path: &str) -> Option<StreamScanResult> {
    let (kind, full) = inspect_worktree_entry(repo_root, rel_path);
    if !matches!(kind, WorktreeEntryKind::RegularFile) {
        return None;
    }
    let (mut file, meta) = af_skill_bundle::fs_no_follow::open_regular_no_follow(&full).ok()?;
    if meta.len() > MAX_CONFLICT_SCAN_BYTES {
        return None;
    }
    let mut scanner = ConflictStreamScanner::new();
    let mut remaining = MAX_CONFLICT_SCAN_BYTES;
    let mut buf = [0u8; 8192];
    while remaining > 0 && !scanner.can_stop_early() {
        let to_read = buf.len().min(remaining as usize);
        let n = read_retry_eintr(&mut file, &mut buf[..to_read]).ok()?;
        if n == 0 {
            break;
        }
        scanner.push(&buf[..n]);
        remaining -= n as u64;
    }
    if remaining == 0 && !scanner.can_stop_early() {
        let mut extra = [0u8; 1];
        if read_retry_eintr(&mut file, &mut extra).ok()? > 0 {
            return None;
        }
    }
    Some(scanner.finish())
}

fn worktree_file_has_conflict_markers(repo_root: &Path, rel_path: &str) -> bool {
    scan_worktree_regular_file(repo_root, rel_path).is_some_and(|scan| scan.has_conflict_markers)
}

fn parse_nul_utf8_paths(raw: &[u8]) -> Vec<String> {
    raw.split(|&b| b == 0)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .map(ToString::to_string)
        .collect()
}

#[derive(Default)]
struct UnmergedEntry {
    stage_mask: u8,
    stages: Vec<(String, String)>,
}

fn parse_unmerged_entries_z(raw: &[u8]) -> std::collections::BTreeMap<String, UnmergedEntry> {
    let mut map: std::collections::BTreeMap<String, UnmergedEntry> =
        std::collections::BTreeMap::new();
    for entry in raw.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Some(tab_idx) = entry.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let meta = std::str::from_utf8(&entry[..tab_idx]).unwrap_or("");
        let mut fields = meta.split_whitespace();
        let mode = fields.next().unwrap_or("").to_string();
        let oid = fields.next().unwrap_or("").to_ascii_lowercase();
        let stage_mask = match fields.next() {
            Some("1") => 1u8 << 1,
            Some("2") => 1u8 << 2,
            Some("3") => 1u8 << 3,
            _ => 0u8,
        };
        let path_bytes = &entry[tab_idx + 1..];
        let key = std::str::from_utf8(path_bytes)
            .ok()
            .and_then(normalize_git_repo_rel_path)
            .unwrap_or_else(|| String::from_utf8_lossy(path_bytes).into_owned());
        let record = map.entry(key).or_default();
        record.stage_mask |= stage_mask;
        if stage_mask != 0 {
            record.stages.push((mode, oid));
        }
    }
    map
}

fn format_conflict_error(reason: &str, files: &[String]) -> GitRefusal {
    let sample = files
        .iter()
        .take(MAX_CONFLICT_REPORTED_FILES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = if files.len() > MAX_CONFLICT_REPORTED_FILES {
        format!(" (+{} more)", files.len() - MAX_CONFLICT_REPORTED_FILES)
    } else {
        String::new()
    };
    (
        StatusCode::CONFLICT,
        "git_unresolved_conflict",
        format!("{reason}: {sample}{suffix}"),
    )
}

fn git_commit_output_error(output: &std::process::Output) -> GitRefusal {
    let msg = String::from_utf8_lossy(&output.stderr);
    let detail = if msg.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        msg.into_owned()
    };
    (StatusCode::CONFLICT, "git_commit_failed", detail)
}

fn path_will_be_restaged(rel: &str, repo_paths: &[String], stage_all: bool) -> bool {
    if !repo_paths.is_empty() {
        return repo_paths.iter().any(|p| {
            rel == p.as_str()
                || rel
                    .strip_prefix(p.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        });
    }
    stage_all
}

fn is_valid_hex_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_batch_blob_header(header: &str) -> Option<(&str, u64)> {
    let mut parts = header.trim_end_matches(['\r', '\n']).split_whitespace();
    let oid = parts.next()?;
    let kind = parts.next()?;
    let size_str = parts.next()?;
    if parts.next().is_some() || !is_valid_hex_oid(oid) || kind != "blob" {
        return None;
    }
    let size = size_str.parse::<u64>().ok()?;
    Some((oid, size))
}

enum BlobInspection {
    OversizedOrInvalid,
    Scanned(StreamScanResult),
}

async fn fetch_cat_file_blobs(
    repo_root: &Path,
    oids: &std::collections::BTreeSet<String>,
) -> Result<std::collections::BTreeMap<String, BlobInspection>, GitRefusal> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let mut result = std::collections::BTreeMap::new();
    if oids.is_empty() {
        return Ok(result);
    }

    let mut check_stdin = Vec::new();
    for oid in oids {
        check_stdin.extend_from_slice(oid.as_bytes());
        check_stdin.push(b'\n');
    }
    let check_out = run_git_with_timeout_and_stdin(
        repo_root,
        &[
            "cat-file",
            "--batch-check=%(objectname) %(objecttype) %(objectsize)",
        ],
        &[],
        true,
        GIT_COMMAND_TIMEOUT,
        Some(check_stdin),
    )
    .await
    .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !check_out.status.success() {
        return Err(git_commit_output_error(&check_out));
    }

    let mut eligible_oids = Vec::new();
    for line in String::from_utf8_lossy(&check_out.stdout).lines() {
        if let Some((oid, size)) = parse_batch_blob_header(line)
            && size <= MAX_CONFLICT_SCAN_BYTES
            && oids.contains(oid)
        {
            eligible_oids.push(oid.to_string());
        }
    }
    for oid in oids {
        if !eligible_oids.contains(oid) {
            result.insert(oid.clone(), BlobInspection::OversizedOrInvalid);
        }
    }
    if eligible_oids.is_empty() {
        return Ok(result);
    }

    let mut batch_stdin = Vec::new();
    for oid in &eligible_oids {
        batch_stdin.extend_from_slice(oid.as_bytes());
        batch_stdin.push(b'\n');
    }
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .args(["cat-file", "--batch"])
        .current_dir(repo_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_commit_failed",
            format!("Failed to spawn git: {e}"),
        )
    })?;
    let child_pid = child.id();
    let writer_guard = child.stdin.take().map(|mut pipe| {
        AbortOnDrop(Some(tokio::spawn(async move {
            let _ = pipe.write_all(&batch_stdin).await;
            let _ = pipe.shutdown().await;
        })))
    });
    let mut reader = child.stdout.take().map(BufReader::new);
    let mut stderr = child.stderr.take();
    let scan_fut = async {
        let mut blobs = std::collections::BTreeMap::new();
        let mut err_buf = Vec::new();
        let read_stderr = async {
            if let Some(ref mut pipe) = stderr {
                let _ = pipe.take(8192).read_to_end(&mut err_buf).await;
            }
            Ok::<(), std::io::Error>(())
        };
        let scan_stdout = async {
            let Some(ref mut buf_reader) = reader else {
                return Err(std::io::Error::other("missing git cat-file stdout"));
            };
            let mut header = String::new();
            for expected_oid in &eligible_oids {
                header.clear();
                let n = buf_reader.read_line(&mut header).await?;
                if n == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "truncated git cat-file response",
                    ));
                }
                let Some((actual_oid, size)) = parse_batch_blob_header(&header) else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "unexpected git cat-file header",
                    ));
                };
                if actual_oid != expected_oid.as_str() || size > MAX_CONFLICT_SCAN_BYTES {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "mismatched git cat-file blob",
                    ));
                }
                let mut scanner = ConflictStreamScanner::new();
                let mut remaining = size;
                let mut buf = [0u8; 8192];
                while remaining > 0 {
                    let to_read = buf.len().min(remaining as usize);
                    buf_reader.read_exact(&mut buf[..to_read]).await?;
                    if !scanner.can_stop_early() {
                        scanner.push(&buf[..to_read]);
                    }
                    remaining -= to_read as u64;
                }
                let mut nl = [0u8; 1];
                buf_reader.read_exact(&mut nl).await?;
                if nl[0] != b'\n' {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "missing trailing newline after git cat-file blob",
                    ));
                }
                blobs.insert(
                    expected_oid.clone(),
                    BlobInspection::Scanned(scanner.finish()),
                );
            }
            Ok::<(), std::io::Error>(())
        };
        let (status, _, _) = tokio::try_join!(child.wait(), scan_stdout, read_stderr)?;
        Ok::<
            (
                std::process::ExitStatus,
                std::collections::BTreeMap<String, BlobInspection>,
                Vec<u8>,
            ),
            std::io::Error,
        >((status, blobs, err_buf))
    };
    match tokio::time::timeout(GIT_COMMAND_TIMEOUT, scan_fut).await {
        Ok(Ok((status, blobs, err_buf))) => {
            drop(writer_guard);
            if !status.success() {
                return Err((
                    StatusCode::CONFLICT,
                    "git_commit_failed",
                    String::from_utf8_lossy(&err_buf).into_owned(),
                ));
            }
            result.extend(blobs);
            Ok(result)
        }
        Ok(Err(e)) => {
            drop(writer_guard);
            drop(reader);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "git_commit_failed",
                format!("Failed running git cat-file: {e}"),
            ))
        }
        Err(_) => {
            drop(writer_guard);
            drop(reader);
            drop(stderr);
            reap_git_child_on_timeout(&mut child, child_pid).await;
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "git_commit_failed",
                format!(
                    "git cat-file timed out after {}s",
                    GIT_COMMAND_TIMEOUT.as_secs()
                ),
            ))
        }
    }
}

fn parse_unsafe_attrs_z(
    raw: &[u8],
    merge_default_is_safe: bool,
    merge_text_driver_is_safe: bool,
) -> Result<std::collections::BTreeSet<String>, String> {
    let mut unsafe_paths = std::collections::BTreeSet::new();
    if raw.is_empty() {
        return Ok(unsafe_paths);
    }
    let Some(body) = raw.strip_suffix(&[0]) else {
        return Err("Unexpected git check-attr output".to_string());
    };
    let tokens: Vec<&[u8]> = body.split(|&b| b == 0).collect();
    if !tokens.len().is_multiple_of(3) {
        return Err("Unexpected git check-attr output".to_string());
    }
    for chunk in tokens.as_chunks::<3>().0 {
        if chunk[0].is_empty() || chunk[1].is_empty() {
            return Err("Unexpected git check-attr output".to_string());
        }
        let path = String::from_utf8_lossy(chunk[0]).into_owned();
        let attr = String::from_utf8_lossy(chunk[1]);
        let value = String::from_utf8_lossy(chunk[2]);
        let forbidden = match attr.as_ref() {
            "merge" => match value.as_ref() {
                "unspecified" => !merge_default_is_safe,
                "set" => false,
                "text" => !merge_text_driver_is_safe,
                _ => true,
            },
            "binary" => !matches!(value.as_ref(), "unspecified" | "unset"),
            "conflict-marker-size" => !matches!(value.as_ref(), "unspecified" | "7"),
            _ => false,
        };
        if forbidden {
            unsafe_paths.insert(path);
        }
    }
    Ok(unsafe_paths)
}

async fn find_unmerged_paths_with_unsafe_attrs(
    repo_root: &Path,
    paths: &[String],
) -> Result<std::collections::BTreeSet<String>, GitRefusal> {
    if paths.is_empty() {
        return Ok(std::collections::BTreeSet::new());
    }
    let merge_text_driver_out =
        run_git_readonly(repo_root, &["config", "--get", "merge.text.driver"])
            .await
            .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    let merge_text_driver_is_safe = if merge_text_driver_out.status.success() {
        false
    } else if merge_text_driver_out.status.code() == Some(1) {
        true
    } else {
        return Err(git_commit_output_error(&merge_text_driver_out));
    };
    let merge_default_out = run_git_readonly(repo_root, &["config", "--get", "merge.default"])
        .await
        .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    let merge_default_is_safe = if merge_default_out.status.success() {
        merge_text_driver_is_safe
            && String::from_utf8_lossy(&merge_default_out.stdout).trim() == "text"
    } else if merge_default_out.status.code() == Some(1) {
        true
    } else {
        return Err(git_commit_output_error(&merge_default_out));
    };
    let mut stdin_bytes = Vec::new();
    for path in paths {
        stdin_bytes.extend_from_slice(path.as_bytes());
        stdin_bytes.push(0);
    }
    let out = run_git_with_timeout_and_stdin(
        repo_root,
        &[
            "check-attr",
            "-z",
            "--stdin",
            "merge",
            "binary",
            "conflict-marker-size",
        ],
        &[],
        true,
        GIT_COMMAND_TIMEOUT,
        Some(stdin_bytes),
    )
    .await
    .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !out.status.success() {
        return Err(git_commit_output_error(&out));
    }
    parse_unsafe_attrs_z(
        &out.stdout,
        merge_default_is_safe,
        merge_text_driver_is_safe,
    )
    .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))
}

async fn find_staged_blobs_with_conflict_markers(
    repo_root: &Path,
    paths: &[String],
) -> Result<Vec<String>, GitRefusal> {
    let target_set: std::collections::BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let stage_out = run_git_readonly(repo_root, &["ls-files", "--stage", "-z"])
        .await
        .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !stage_out.status.success() {
        return Err(git_commit_output_error(&stage_out));
    }

    let mut oid_to_paths: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for entry in stage_out.stdout.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Some(tab_idx) = entry.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let Ok(meta) = std::str::from_utf8(&entry[..tab_idx]) else {
            continue;
        };
        let mut fields = meta.split_whitespace();
        let mode = fields.next().unwrap_or("");
        let oid = fields.next().unwrap_or("");
        let stage = fields.next().unwrap_or("");
        if stage != "0" || !matches!(mode, "100644" | "100755") || !is_valid_hex_oid(oid) {
            continue;
        }
        let Ok(raw_path) = std::str::from_utf8(&entry[tab_idx + 1..]) else {
            continue;
        };
        let Some(norm_path) = normalize_git_repo_rel_path(raw_path) else {
            continue;
        };
        if target_set.contains(norm_path.as_str()) {
            oid_to_paths
                .entry(oid.to_ascii_lowercase())
                .or_default()
                .push(norm_path);
        }
    }
    if oid_to_paths.is_empty() {
        return Ok(Vec::new());
    }

    let oid_set: std::collections::BTreeSet<String> = oid_to_paths.keys().cloned().collect();
    let inspected = fetch_cat_file_blobs(repo_root, &oid_set).await?;
    let mut conflicted = Vec::new();
    for (oid, blob_state) in inspected {
        if let BlobInspection::Scanned(scan) = blob_state
            && scan.has_conflict_markers
            && let Some(matched) = oid_to_paths.get(&oid)
        {
            conflicted.extend(matched.iter().cloned());
        }
    }
    Ok(conflicted)
}

async fn resolve_repo_root_and_prefix(workdir: &Path) -> Result<(PathBuf, PathBuf), GitRefusal> {
    let out = run_git_readonly(workdir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !out.status.success() {
        return Err(git_commit_output_error(&out));
    }
    let raw_root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let canon_root = fs::canonicalize(&raw_root).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_commit_failed",
            format!("Failed to resolve repository root: {e}"),
        )
    })?;
    let canon_workdir = fs::canonicalize(workdir).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_commit_failed",
            format!("Failed to resolve session working directory: {e}"),
        )
    })?;
    let prefix = canon_workdir
        .strip_prefix(&canon_root)
        .map(Path::to_path_buf)
        .map_err(|_| {
            (
                StatusCode::CONFLICT,
                "git_commit_failed",
                "Session working directory is outside repository root".to_string(),
            )
        })?;
    Ok((canon_root, prefix))
}

async fn ensure_no_unresolved_conflicts(
    repo_root: &Path,
    repo_paths: &[String],
    stage_all: bool,
    safe_untracked_repo_rel: &[String],
) -> Result<(), GitRefusal> {
    let mut worktree_to_stage = std::collections::BTreeSet::new();
    if !repo_paths.is_empty() {
        for rel in repo_paths {
            let (kind, _) = inspect_worktree_entry(repo_root, rel);
            match kind {
                WorktreeEntryKind::RegularFile => {
                    worktree_to_stage.insert(rel.clone());
                }
                WorktreeEntryKind::Other => {
                    let full = repo_root.join(rel);
                    if fs::symlink_metadata(&full).ok().is_some_and(|m| m.is_dir()) {
                        let dir_out = run_git_readonly(
                            repo_root,
                            &[
                                "--literal-pathspecs",
                                "ls-files",
                                "--modified",
                                "--others",
                                "--exclude-standard",
                                "-z",
                                "--",
                                rel,
                            ],
                        )
                        .await
                        .map_err(|msg| {
                            (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg)
                        })?;
                        if !dir_out.status.success() {
                            return Err(git_commit_output_error(&dir_out));
                        }
                        for entry in parse_nul_utf8_paths(&dir_out.stdout) {
                            if let Some(norm) = normalize_git_repo_rel_path(&entry) {
                                worktree_to_stage.insert(norm);
                            }
                        }
                    }
                }
                WorktreeEntryKind::Missing | WorktreeEntryKind::Symlink => {}
            }
        }
    } else if stage_all {
        let mod_out = run_git_readonly(
            repo_root,
            &["diff", "--name-only", "--diff-filter=ACMRT", "-z"],
        )
        .await
        .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
        if !mod_out.status.success() {
            return Err(git_commit_output_error(&mod_out));
        }
        for raw in parse_nul_utf8_paths(&mod_out.stdout) {
            if let Some(norm) = normalize_git_repo_rel_path(&raw) {
                worktree_to_stage.insert(norm);
            }
        }
        for rel in safe_untracked_repo_rel {
            worktree_to_stage.insert(rel.clone());
        }
    }

    let unmerged_out = run_git_readonly(repo_root, &["ls-files", "--unmerged", "-z"])
        .await
        .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !unmerged_out.status.success() {
        return Err(git_commit_output_error(&unmerged_out));
    }
    if !unmerged_out.stdout.is_empty() {
        let unmerged_entries = parse_unmerged_entries_z(&unmerged_out.stdout);
        let mut unresolved_unmerged = Vec::new();
        let mut candidate_paths = Vec::new();
        let mut candidate_oids = std::collections::BTreeSet::new();
        for (rel, entry) in &unmerged_entries {
            let will_stage = path_will_be_restaged(rel, repo_paths, stage_all);
            let has_both_sides =
                (entry.stage_mask & (1u8 << 2)) != 0 && (entry.stage_mask & (1u8 << 3)) != 0;
            let all_regular_modes = !entry.stages.is_empty()
                && entry.stages.iter().all(|(mode, oid)| {
                    matches!(mode.as_str(), "100644" | "100755") && is_valid_hex_oid(oid)
                });
            if !will_stage || !has_both_sides || !all_regular_modes {
                unresolved_unmerged.push(rel.clone());
                continue;
            }
            let Some(scan) = scan_worktree_regular_file(repo_root, rel) else {
                unresolved_unmerged.push(rel.clone());
                continue;
            };
            if scan.is_binary || scan.has_conflict_markers {
                unresolved_unmerged.push(rel.clone());
                continue;
            }
            candidate_paths.push(rel.clone());
            for (_, oid) in &entry.stages {
                candidate_oids.insert(oid.clone());
            }
        }
        if !unresolved_unmerged.is_empty() {
            return Err(format_conflict_error(
                "Unresolved merge conflicts remain in index",
                &unresolved_unmerged,
            ));
        }
        let unsafe_attrs =
            find_unmerged_paths_with_unsafe_attrs(repo_root, &candidate_paths).await?;
        if !unsafe_attrs.is_empty() {
            let files: Vec<String> = unsafe_attrs.into_iter().collect();
            return Err(format_conflict_error(
                "Unresolved merge conflicts remain in index",
                &files,
            ));
        }
        let stage_blobs = fetch_cat_file_blobs(repo_root, &candidate_oids).await?;
        for rel in &candidate_paths {
            let Some(entry) = unmerged_entries.get(rel) else {
                continue;
            };
            let has_non_text_stage = entry.stages.iter().any(|(_, oid)| {
                !matches!(
                    stage_blobs.get(oid),
                    Some(BlobInspection::Scanned(scan)) if !scan.is_binary
                )
            });
            if has_non_text_stage {
                unresolved_unmerged.push(rel.clone());
            }
        }
        if !unresolved_unmerged.is_empty() {
            return Err(format_conflict_error(
                "Unresolved merge conflicts remain in index",
                &unresolved_unmerged,
            ));
        }
    }

    let staged_out = run_git_readonly(
        repo_root,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=ACMRT",
            "-z",
        ],
    )
    .await
    .map_err(|msg| (StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg))?;
    if !staged_out.status.success() {
        return Err(git_commit_output_error(&staged_out));
    }
    let staged_paths: Vec<String> = parse_nul_utf8_paths(&staged_out.stdout)
        .into_iter()
        .filter_map(|p| normalize_git_repo_rel_path(&p))
        .collect();

    let mut conflicts = std::collections::BTreeSet::new();
    for rel in &worktree_to_stage {
        if worktree_file_has_conflict_markers(repo_root, rel) {
            conflicts.insert(rel.clone());
        }
    }

    let staged_only: Vec<String> = staged_paths
        .into_iter()
        .filter(|rel| {
            if worktree_to_stage.contains(rel) {
                return false;
            }
            if path_will_be_restaged(rel, repo_paths, stage_all) {
                let (kind, _) = inspect_worktree_entry(repo_root, rel);
                if matches!(
                    kind,
                    WorktreeEntryKind::Missing | WorktreeEntryKind::Symlink
                ) {
                    return false;
                }
            }
            true
        })
        .collect();
    if !staged_only.is_empty() {
        for rel in find_staged_blobs_with_conflict_markers(repo_root, &staged_only).await? {
            conflicts.insert(rel);
        }
    }

    if !conflicts.is_empty() {
        let files: Vec<String> = conflicts.into_iter().collect();
        return Err(format_conflict_error(
            "Unresolved conflict markers detected",
            &files,
        ));
    }

    Ok(())
}

pub(crate) fn is_safe_git_ref(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.starts_with('-')
        && raw.chars().all(|c| !c.is_control() && !c.is_whitespace())
}

pub(crate) fn is_safe_repo_rel_path(raw: &str) -> bool {
    if raw.is_empty() || raw.starts_with('-') || raw.contains('\0') {
        return false;
    }
    let p = Path::new(raw);
    !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn parse_ahead_behind(tracking: &str) -> (u64, u64) {
    let trimmed = tracking.trim_end();
    let Some(open) = trimmed.rfind('[') else {
        return (0, 0);
    };
    let Some(inner) = trimmed[open + 1..].strip_suffix(']') else {
        return (0, 0);
    };
    let mut ahead = 0u64;
    let mut behind = 0u64;
    for part in inner.split(',') {
        let token = part.trim();
        if let Some(n) = token.strip_prefix("ahead ") {
            ahead = n.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(n) = token.strip_prefix("behind ") {
            behind = n.trim().parse::<u64>().unwrap_or(0);
        }
    }
    (ahead, behind)
}

const MAX_GIT_STATUS_FILES: usize = 1_000;
const MAX_GIT_STATUS_STDOUT_BYTES: usize = 2 * 1024 * 1024;
const GIT_STATUS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

fn is_sensitive_untracked_git_status_path(rel_path: &str) -> bool {
    if crate::policy_shadow::is_forbidden_config_filename(rel_path)
        || af_policy::is_protected_write_target(rel_path, &[])
    {
        return true;
    }
    for seg in rel_path.split('/') {
        if seg.is_empty() {
            continue;
        }
        if crate::policy_shadow::is_forbidden_config_filename(seg) {
            return true;
        }
        let lower = seg.to_ascii_lowercase();
        if matches!(lower.as_str(), ".ssh" | ".gnupg" | ".aws")
            || crate::swarm_scope_core::PROTECTED_ROOT_DIRS.contains(&lower.as_str())
        {
            return true;
        }
    }
    false
}

fn parse_git_status_output_z(
    raw: &[u8],
    max_files: usize,
) -> (Option<String>, u64, u64, Vec<Value>, bool) {
    let parsed = crate::swarm_scope_core::parse_porcelain_v1_z_entries(raw);
    let mut branch: Option<String> = None;
    let mut ahead = 0u64;
    let mut behind = 0u64;
    if let Some(rest) = parsed.branch_header {
        let head = rest.strip_prefix("No commits yet on ").unwrap_or(&rest);
        let (b_raw, tracking) = match head.split_once("...") {
            Some((local, remote_info)) => (local, Some(remote_info)),
            None => (head, None),
        };
        let b = b_raw.trim();
        if !b.is_empty() && !matches!(b, "HEAD (no branch)" | "HEAD" | "(no branch)") {
            branch = Some(b.to_string());
        }
        if let Some(track) = tracking {
            (ahead, behind) = parse_ahead_behind(track);
        }
    }
    let mut files = Vec::new();
    let mut truncated = false;
    for entry in parsed.entries {
        if entry.index == '?'
            && entry.working_tree == '?'
            && is_sensitive_untracked_git_status_path(&entry.path)
        {
            continue;
        }
        if files.len() >= max_files {
            truncated = true;
            break;
        }
        let mut item = json!({
            "path": entry.path,
            "index": entry.index.to_string(),
            "workingTree": entry.working_tree.to_string(),
            "status": format!("{}{}", entry.index, entry.working_tree)
        });
        if let Some(orig_path) = entry.orig_path
            && let Some(obj) = item.as_object_mut()
        {
            obj.insert("origPath".to_string(), Value::String(orig_path));
        }
        files.push(item);
    }
    (branch, ahead, behind, files, truncated)
}

async fn run_git_status_porcelain_z(
    boundary: &PinnedGitBoundary,
) -> Result<(Vec<u8>, bool), PinnedGitError> {
    use tokio::io::AsyncReadExt;

    boundary.verify().await?;
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_COMMON_DIR", boundary.git_common_dir_env.as_str())
        .args([
            boundary.git_dir_arg.as_str(),
            boundary.work_tree_arg.as_str(),
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "status",
            "--porcelain=v1",
            "-b",
            "-z",
            "--untracked-files=all",
        ])
        .current_dir(&boundary.workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| PinnedGitError::CommandFailed(format!("Failed to spawn git: {e}")))?;
    let mut stdout = child.stdout.take().ok_or_else(|| {
        PinnedGitError::CommandFailed("Failed to capture git status stdout".to_string())
    })?;
    let stderr_handle = child.stderr.take().map(|err_pipe| {
        tokio::spawn(async move {
            let mut err_buf = Vec::new();
            let _ = err_pipe.take(8192).read_to_end(&mut err_buf).await;
            err_buf
        })
    });

    let read_fut = async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut stdout_truncated = false;
        let mut nul_count = 0usize;
        let max_nul_budget = MAX_GIT_STATUS_FILES.saturating_mul(2).saturating_add(16);
        loop {
            let n = stdout.read(&mut chunk).await.map_err(|e| {
                PinnedGitError::CommandFailed(format!("Failed reading git status stdout: {e}"))
            })?;
            if n == 0 {
                break;
            }
            let remaining = MAX_GIT_STATUS_STDOUT_BYTES.saturating_sub(buf.len());
            if n > remaining {
                buf.extend_from_slice(&chunk[..remaining]);
                stdout_truncated = true;
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            nul_count = nul_count.saturating_add(chunk[..n].iter().filter(|&&b| b == 0).count());
            if nul_count >= max_nul_budget {
                stdout_truncated = true;
                break;
            }
        }
        Ok::<(Vec<u8>, bool), PinnedGitError>((buf, stdout_truncated))
    };

    let (mut buf, stdout_truncated) = match tokio::time::timeout(GIT_STATUS_TIMEOUT, read_fut).await
    {
        Ok(res) => res?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(PinnedGitError::CommandFailed(
                "git status timed out".to_string(),
            ));
        }
    };

    if stdout_truncated {
        drop(stdout);
        let _ = child.kill().await;
        let _ = child.wait().await;
        boundary.verify().await?;
        if let Some(last_nul) = buf.iter().rposition(|&b| b == 0) {
            buf.truncate(last_nul + 1);
        } else {
            buf.clear();
        }
        return Ok((buf, true));
    }

    let status = match tokio::time::timeout(GIT_STATUS_TIMEOUT, child.wait()).await {
        Ok(Ok(st)) => st,
        Ok(Err(e)) => {
            return Err(PinnedGitError::CommandFailed(format!(
                "Failed waiting for git status: {e}"
            )));
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(PinnedGitError::CommandFailed(
                "git status timed out".to_string(),
            ));
        }
    };
    boundary.verify().await?;
    if !status.success() {
        let stderr_bytes = match stderr_handle {
            Some(h) => h.await.unwrap_or_default(),
            None => Vec::new(),
        };
        return Err(PinnedGitError::CommandFailed(
            String::from_utf8_lossy(&stderr_bytes).into_owned(),
        ));
    }
    Ok((buf, false))
}

fn unescape_git_c_quoted_path(raw: &str) -> String {
    let trimmed = raw.strip_suffix('\t').unwrap_or(raw);
    if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return trimmed.to_string();
    }
    let bytes = &trimmed.as_bytes()[1..trimmed.len() - 1];
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'\\' && idx + 1 < bytes.len() {
            let next = bytes[idx + 1];
            let mapped = match next {
                b'a' => Some(0x07u8),
                b'b' => Some(0x08u8),
                b'f' => Some(0x0cu8),
                b'n' => Some(b'\n'),
                b'r' => Some(b'\r'),
                b't' => Some(b'\t'),
                b'v' => Some(0x0bu8),
                b'\\' => Some(b'\\'),
                b'"' => Some(b'"'),
                _ => None,
            };
            if let Some(ch) = mapped {
                out.push(ch);
                idx += 2;
                continue;
            }
            if idx + 3 < bytes.len()
                && (b'0'..=b'7').contains(&bytes[idx + 1])
                && (b'0'..=b'7').contains(&bytes[idx + 2])
                && (b'0'..=b'7').contains(&bytes[idx + 3])
            {
                let value = ((bytes[idx + 1] - b'0') << 6)
                    | ((bytes[idx + 2] - b'0') << 3)
                    | (bytes[idx + 3] - b'0');
                out.push(value);
                idx += 4;
                continue;
            }
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn strip_diff_header_prefix_and_unescape(raw: &str, marker: &str, side: &str) -> Option<String> {
    let after_marker = raw.strip_prefix(marker)?;
    let trimmed = after_marker.strip_suffix('\t').unwrap_or(after_marker);
    if let Some(rest) = trimmed.strip_prefix(side) {
        return Some(unescape_git_c_quoted_path(rest));
    }
    if trimmed.len() >= 2
        && trimmed.starts_with('"')
        && trimmed.ends_with('"')
        && let Some(inner) = unescape_git_c_quoted_path(trimmed).strip_prefix(side)
    {
        return Some(inner.to_string());
    }
    None
}

fn parse_diff_git_header_b_path(header: &str) -> String {
    let Some(rest) = header.strip_prefix("diff --git ") else {
        return String::new();
    };
    if let Some((_, quoted_rhs)) = rest.rsplit_once(" \"b/")
        && quoted_rhs.ends_with('"')
    {
        let full_quoted = format!("\"b/{quoted_rhs}");
        return unescape_git_c_quoted_path(&full_quoted)
            .strip_prefix("b/")
            .unwrap_or_default()
            .to_string();
    }
    rest.rsplit_once(" b/")
        .map(|(_, rhs)| unescape_git_c_quoted_path(rhs))
        .unwrap_or_default()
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
        let mut path = parse_diff_git_header_b_path(header);
        for line in section.lines().skip(1) {
            if line.starts_with("@@")
                || line == "GIT binary patch"
                || line.starts_with("Binary files ")
            {
                break;
            }
            if let Some(p) = strip_diff_header_prefix_and_unescape(line, "+++ ", "b/") {
                path = p;
                break;
            }
            if let Some(p) = strip_diff_header_prefix_and_unescape(line, "--- ", "a/")
                && path.is_empty()
            {
                path = p;
            }
            if let Some(p) = line.strip_prefix("rename to ") {
                path = unescape_git_c_quoted_path(p);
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

#[cfg(test)]
fn parse_numstat_files_z(raw: &[u8], diff_text: &str) -> Vec<Value> {
    parse_numstat_files_z_checked(raw, diff_text).0
}

fn parse_numstat_files_z_checked(raw: &[u8], diff_text: &str) -> (Vec<Value>, bool) {
    let patches = split_unified_diff_by_file(diff_text);
    let mut files = Vec::new();
    let mut incomplete = false;
    let mut parts = raw.split(|b| *b == 0);
    while let Some(entry) = parts.next() {
        if entry.is_empty() {
            continue;
        }
        let Ok(header) = std::str::from_utf8(entry) else {
            incomplete = true;
            continue;
        };
        let mut cols = header.splitn(3, '\t');
        let (Some(add), Some(del), Some(path_field)) = (cols.next(), cols.next(), cols.next())
        else {
            incomplete = true;
            continue;
        };
        let (old_path, new_path) = if path_field.is_empty() {
            let Some(old_raw) = parts.next() else {
                incomplete = true;
                break;
            };
            let Some(new_raw) = parts.next() else {
                incomplete = true;
                break;
            };
            let (Ok(old_s), Ok(new_s)) =
                (std::str::from_utf8(old_raw), std::str::from_utf8(new_raw))
            else {
                incomplete = true;
                continue;
            };
            (Some(old_s), new_s)
        } else {
            (None, path_field)
        };
        let binary = add.trim() == "-" && del.trim() == "-";
        let matched = patches.iter().find(|(p, _, _)| p == new_path);
        let (patch, change) = match matched {
            Some((_, sec, ch)) => (sec.clone(), *ch),
            None => (
                String::new(),
                if old_path.is_some() {
                    "rename"
                } else {
                    "modify"
                },
            ),
        };
        let mut file = json!({
            "path": new_path,
            "change": change,
            "additions": add.parse::<u64>().unwrap_or(0),
            "deletions": del.parse::<u64>().unwrap_or(0),
            "binary": binary,
            "patch": patch
        });
        if let Some(old) = old_path {
            file["previousPath"] = json!(old);
        }
        files.push(file);
    }
    (files, incomplete)
}

const MAX_UNTRACKED_DIFF_FILES: usize = 50;
const MAX_UNTRACKED_DIFF_FILE_BYTES: usize = 256 * 1024;

fn synthesize_added_file_patch(path: &str, content: &str) -> (String, usize) {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return (
            format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n"
            ),
            0,
        );
    }
    let mut patch = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in &lines {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    (patch, lines.len())
}

fn headerless_hunk_header(body: &str) -> Option<String> {
    let mut additions = 0usize;
    let mut deletions = 0usize;
    for line in body.split_inclusive('\n') {
        if line.starts_with('\\') {
            continue;
        }
        if line.starts_with('+') {
            if deletions > 0 {
                return None;
            }
            additions += 1;
        } else if line.starts_with('-') {
            if additions > 0 {
                return None;
            }
            deletions += 1;
        } else {
            return None;
        }
    }
    if additions > 0 {
        Some(format!("@@ -0,0 +1,{additions} @@\n"))
    } else if deletions > 0 {
        Some(format!("@@ -1,{deletions} +0,0 @@\n"))
    } else {
        None
    }
}

fn with_file_header(path: &str, change: &str, patch: String) -> String {
    let (mut offset, mut old_header, mut plain_header) = (0, None, None);
    let mut has_hunk = false;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@") {
            has_hunk = true;
            break;
        }
        if line.starts_with("diff --git ") {
            return patch;
        }
        if line.starts_with("+++ ") {
            plain_header = plain_header.or(old_header);
        }
        old_header = line.starts_with("--- ").then_some(offset);
        offset += line.len();
    }
    let mut out = format!("diff --git a/{path} b/{path}\n");
    if plain_header.is_none() {
        let old = if change == "add" {
            "/dev/null".to_string()
        } else {
            format!("a/{path}")
        };
        let new = if change == "delete" {
            "/dev/null".to_string()
        } else {
            format!("b/{path}")
        };
        out.push_str(&format!("--- {old}\n+++ {new}\n"));
    }
    let body = &patch[plain_header.unwrap_or(0)..];
    if body.is_empty() {
        out.pop();
    } else if !has_hunk
        && plain_header.is_none()
        && let Some(hunk) = headerless_hunk_header(body)
    {
        out.push_str(&hunk);
    }
    out.push_str(body);
    out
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
    let (patch, additions, deletions, binary) = match record["patch"].as_str() {
        Some(patch) => {
            let patch = with_file_header(path, change, patch.to_string());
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
            (patch, additions, deletions, binary)
        }
        None if change == "add" => {
            if let Some(new_text) = record
                .get("newText")
                .or_else(|| record.get("content"))
                .and_then(Value::as_str)
            {
                let (synthesized, adds) = synthesize_added_file_patch(path, new_text);
                (synthesized, adds, 0, false)
            } else {
                (with_file_header(path, change, String::new()), 0, 0, false)
            }
        }
        None => return None,
    };
    Some(json!({
        "path": path, "change": change, "patch": patch,
        "additions": additions, "deletions": deletions, "binary": binary,
    }))
}

async fn append_untracked_files_to_diff(
    boundary: &PinnedGitBoundary,
    use_toplevel: bool,
    diff_text: &mut String,
    files: &mut Vec<Value>,
    track_policy_truncation: bool,
    omit_oversized: bool,
    patch_budget_used: &mut usize,
) -> Result<(bool, bool, bool), PinnedGitError> {
    let (scan_dir, root_handle, repo_prefix) = if use_toplevel {
        (
            boundary.toplevel.as_path(),
            boundary.try_clone_toplevel_handle()?,
            "",
        )
    } else {
        (
            boundary.workdir.as_path(),
            boundary.try_clone_workdir_handle()?,
            boundary.repo_prefix.as_str(),
        )
    };
    let out = match boundary
        .run_readonly_in(
            scan_dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .await
    {
        Ok(out) => out,
        Err(err @ PinnedGitError::Changed(_)) => return Err(err),
        Err(PinnedGitError::CommandFailed(_)) => return Ok((false, false, true)),
    };
    if !out.status.success() {
        return Ok((false, false, true));
    }
    let existing_paths: std::collections::HashSet<String> = files
        .iter()
        .filter_map(|f| {
            f.get("path")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .collect();
    let prefix_owned = repo_prefix.to_string();
    let initial_count = *patch_budget_used;
    let stdout = out.stdout;
    let Ok((extra_diff, extra_files, policy_truncated, any_truncated, listing_incomplete, new_count)) =
        tokio::task::spawn_blocking(move || {
            let mut seen = existing_paths;
            let mut patch_buf = String::new();
            let mut added_files = Vec::new();
            let mut added_count = initial_count;
            let mut truncated = false;
            let mut any_truncated = false;
            let mut listing_incomplete = false;
            for raw_rel in stdout.split(|b| *b == 0) {
                if raw_rel.is_empty() {
                    continue;
                }
                let Ok(rel_path) = std::str::from_utf8(raw_rel) else {
                    listing_incomplete = true;
                    continue;
                };
                let repo_rel = format!("{prefix_owned}{rel_path}");
                if seen.contains(&repo_rel) {
                    continue;
                }
                if added_count >= MAX_UNTRACKED_DIFF_FILES {
                    any_truncated = true;
                    if !track_policy_truncation {
                        break;
                    }
                    if af_adr_lint::lexer::Language::from_path(&repo_rel).is_none() {
                        continue;
                    }
                    if open_regular_under_root_no_follow(&root_handle, rel_path).is_some() {
                        truncated = true;
                        break;
                    }
                    continue;
                }
                let Some((mut file, meta)) =
                    open_regular_under_root_no_follow(&root_handle, rel_path)
                else {
                    listing_incomplete = true;
                    continue;
                };
                if meta.len() > MAX_UNTRACKED_DIFF_FILE_BYTES as u64 {
                    any_truncated = true;
                    if track_policy_truncation
                        && af_adr_lint::lexer::Language::from_path(&repo_rel).is_some()
                    {
                        truncated = true;
                    }
                    if omit_oversized {
                        continue;
                    }
                }
                added_count += 1;
                seen.insert(repo_rel.clone());
                let (patch, additions, binary) = if meta.len() > MAX_UNTRACKED_DIFF_FILE_BYTES as u64
                {
                    (
                        format!(
                            "diff --git a/{repo_rel} b/{repo_rel}\nnew file mode 100644\nBinary files /dev/null and b/{repo_rel} differ\n"
                        ),
                        0usize,
                        true,
                    )
                } else {
                    use std::io::Read;
                    let mut bytes = Vec::with_capacity(
                        meta.len().min(MAX_UNTRACKED_DIFF_FILE_BYTES as u64) as usize,
                    );
                    match (&mut file)
                        .take((MAX_UNTRACKED_DIFF_FILE_BYTES + 1) as u64)
                        .read_to_end(&mut bytes)
                    {
                        Ok(_) if bytes.len() > MAX_UNTRACKED_DIFF_FILE_BYTES => {
                            any_truncated = true;
                            if track_policy_truncation
                                && af_adr_lint::lexer::Language::from_path(&repo_rel).is_some()
                            {
                                truncated = true;
                            }
                            if omit_oversized {
                                added_count -= 1;
                                continue;
                            }
                            (
                                format!(
                                    "diff --git a/{repo_rel} b/{repo_rel}\nnew file mode 100644\nBinary files /dev/null and b/{repo_rel} differ\n"
                                ),
                                0usize,
                                true,
                            )
                        }
                        Ok(_) => {
                            if bytes.contains(&0) {
                                (
                                    format!(
                                        "diff --git a/{repo_rel} b/{repo_rel}\nnew file mode 100644\nBinary files /dev/null and b/{repo_rel} differ\n"
                                    ),
                                    0usize,
                                    true,
                                )
                            } else if let Ok(text) = String::from_utf8(bytes) {
                                let (synthesized, adds) =
                                    synthesize_added_file_patch(&repo_rel, &text);
                                (synthesized, adds, false)
                            } else {
                                (
                                    format!(
                                        "diff --git a/{repo_rel} b/{repo_rel}\nnew file mode 100644\nBinary files /dev/null and b/{repo_rel} differ\n"
                                    ),
                                    0usize,
                                    true,
                                )
                            }
                        }
                        Err(_) => {
                            listing_incomplete = true;
                            continue;
                        }
                    }
                };
                if !patch_buf.is_empty() && !patch_buf.ends_with('\n') {
                    patch_buf.push('\n');
                }
                patch_buf.push_str(&patch);
                added_files.push(json!({
                    "path": repo_rel,
                    "change": "add",
                    "additions": additions,
                    "deletions": 0,
                    "binary": binary,
                    "patch": patch,
                }));
            }
            (
                patch_buf,
                added_files,
                truncated,
                any_truncated,
                listing_incomplete,
                added_count,
            )
        })
        .await
    else {
        return Ok((false, false, true));
    };
    *patch_budget_used = new_count;
    if !extra_diff.is_empty() {
        if !diff_text.is_empty() && !diff_text.ends_with('\n') {
            diff_text.push('\n');
        }
        diff_text.push_str(&extra_diff);
    }
    files.extend(extra_files);
    Ok((policy_truncated, any_truncated, listing_incomplete))
}

fn load_diff_turns(
    db: &af_desk_db::DeskDb,
    session_id: &str,
) -> Result<Vec<Value>, af_desk_db::DbError> {
    let turns = db.list_turns(session_id)?;
    if turns.is_empty() {
        return Ok(Vec::new());
    }
    let evidence_turns: std::collections::HashSet<(String, String)> = db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT thread_id, turn_id FROM items \
             WHERE session_id = ?1 \
               AND kind IN ('assistant_message', 'error') \
               AND json_valid(data) \
               AND json_type(data, '$.fileEvidence.files') = 'array'",
        )?;
        let rows = stmt.query_map([session_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut set = std::collections::HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        Ok(set)
    })?;
    let mut out = Vec::new();
    for (idx, turn) in turns.into_iter().enumerate() {
        if !evidence_turns.contains(&(turn.thread_id, turn.id.clone())) {
            continue;
        }
        let n = (idx + 1) as u64;
        let at = turn.completed_at.unwrap_or(turn.started_at);
        out.push(json!({
            "id": turn.id,
            "index": n,
            "label": format!("{n}턴"),
            "at": at,
        }));
    }
    Ok(out)
}

fn extract_historical_risk_inputs(evidence: &Value) -> (Vec<Value>, bool) {
    let mut risk_files = Vec::new();
    let mut incomplete = evidence["truncated"] == true;
    for record in evidence["files"].as_array().into_iter().flatten() {
        if record["state"] != "applied" {
            continue;
        }
        if record["patchTruncated"] == true {
            incomplete = true;
        }
        let raw_action = record["action"].as_str().unwrap_or("");
        let change = match raw_action {
            "edit" => "modify",
            action @ ("add" | "delete" | "rename" | "modify") => action,
            _ => {
                incomplete = true;
                "modify"
            }
        };
        let path = record["path"].as_str().map(str::trim).unwrap_or("");
        if path.is_empty() {
            incomplete = true;
            continue;
        }
        let previous_path = record
            .get("previousPath")
            .or_else(|| record.get("oldPath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_patch = record
            .get("patch")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.is_empty());
        if matches!(change, "modify" | "delete") && !has_patch {
            incomplete = true;
        }
        if change == "rename" && previous_path.is_none() {
            incomplete = true;
        }
        let binary = record
            .get("binary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut entry = json!({
            "path": path,
            "change": change,
            "binary": binary,
        });
        if let Some(prev) = previous_path {
            entry["previousPath"] = json!(prev);
        }
        risk_files.push(entry);
    }
    (risk_files, incomplete)
}

struct PinnedReadRoot {
    raw: PathBuf,
    canon: PathBuf,
    id: af_skill_bundle::fs_no_follow::DirIdentity,
}

struct FileReadPathResolver {
    repo_toplevel: Option<PathBuf>,
    session_root: Option<PinnedReadRoot>,
    project_root_matches_session: bool,
}

fn open_pinned_read_root(raw: &Path) -> Option<PinnedReadRoot> {
    if !raw.is_dir() {
        return None;
    }
    let canon = fs::canonicalize(raw).ok()?;
    if !canon.is_dir() {
        return None;
    }
    let (handle, resolved) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&canon).ok()?;
    let id = handle.identity().ok()?;
    Some(PinnedReadRoot {
        raw: raw.to_path_buf(),
        canon: resolved,
        id,
    })
}

fn normalized_rel_path_string(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s == "." || s == ".." {
                    return None;
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn normalize_repo_rel_components(raw: &str) -> Option<PathBuf> {
    if raw.ends_with('/') || !is_safe_repo_rel_path(raw) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn candidate_session_rel_for_repo_path(
    repo_toplevel: &Path,
    session_canon: &Path,
    raw_repo_path: &str,
) -> Option<String> {
    let session_prefix = session_canon.strip_prefix(repo_toplevel).ok()?;
    let repo_rel = normalize_repo_rel_components(raw_repo_path)?;
    let inside = repo_rel.strip_prefix(session_prefix).ok()?;
    normalized_rel_path_string(inside)
}

fn candidate_session_rel_for_historical_path(
    repo_toplevel: Option<&Path>,
    session_root: &PinnedReadRoot,
    raw_path: &str,
) -> Option<String> {
    if raw_path.is_empty() || raw_path.ends_with('/') || raw_path.contains('\0') {
        return None;
    }
    let path = Path::new(raw_path);
    if path.is_absolute() {
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        let inside = path
            .strip_prefix(&session_root.canon)
            .or_else(|_| path.strip_prefix(&session_root.raw))
            .ok()?;
        return normalized_rel_path_string(inside);
    }
    let toplevel = repo_toplevel?;
    if toplevel != session_root.canon.as_path() {
        return None;
    }
    let repo_rel = normalize_repo_rel_components(raw_path)?;
    normalized_rel_path_string(&repo_rel)
}

async fn build_file_read_path_resolver(
    ctx: &Batch3Context<'_>,
    session: &af_desk_db::models::SessionRecord,
    repo_toplevel: Option<PathBuf>,
) -> FileReadPathResolver {
    let Ok(session_dir_str) =
        crate::session_runner::resolve_session_read_workspace_dir(ctx.db, ctx.data_dir, session)
            .await
    else {
        return FileReadPathResolver {
            repo_toplevel,
            session_root: None,
            project_root_matches_session: false,
        };
    };
    let project_path = match session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    {
        Some(pid) => run_db(ctx.db, move |db| db.get_project(&pid))
            .await
            .ok()
            .filter(|proj| proj.archived_at.is_none() && !proj.path.trim().is_empty())
            .map(|proj| PathBuf::from(proj.path))
            .filter(|path| path.is_absolute()),
        None => None,
    };
    let session_dir = PathBuf::from(session_dir_str);
    let resolved = tokio::task::spawn_blocking(move || {
        let session_root = open_pinned_read_root(&session_dir);
        let project_root_matches_session = match (&session_root, &project_path) {
            (Some(s_root), Some(proj_path)) => {
                open_pinned_read_root(proj_path).is_some_and(|p_root| p_root.id == s_root.id)
            }
            _ => false,
        };
        let canon_top = repo_toplevel.map(|t| fs::canonicalize(&t).unwrap_or(t));
        (canon_top, session_root, project_root_matches_session)
    })
    .await
    .ok();
    match resolved {
        Some((canon_top, session_root, project_root_matches_session)) => FileReadPathResolver {
            repo_toplevel: canon_top,
            session_root,
            project_root_matches_session,
        },
        None => FileReadPathResolver {
            repo_toplevel: None,
            session_root: None,
            project_root_matches_session: false,
        },
    }
}

const DENIED_READ_DIR_SEGMENTS: &[&str] = &[".git", ".agent-flow", ".ssh", ".aws", "node_modules"];

fn is_denied_read_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        return true;
    }
    if DENIED_READ_DIR_SEGMENTS.contains(&lower.as_str()) {
        return true;
    }
    crate::policy_shadow::is_forbidden_config_filename(segment)
        || crate::artifact_security::is_forbidden_secret_filename(segment)
}

fn is_valid_project_viewer_rel_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.chars().any(char::is_control)
    {
        return false;
    }
    for (idx, seg) in rel.split('/').enumerate() {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
        if idx == 0 && seg.contains(':') {
            return false;
        }
        if is_denied_read_segment(seg) {
            return false;
        }
    }
    true
}

fn can_open_regular_file_under_root(
    root_handle: &af_skill_bundle::fs_no_follow::PinnedDirHandle,
    rel: &str,
) -> bool {
    if rel.is_empty() || rel.contains('\0') {
        return false;
    }
    #[cfg(not(unix))]
    if rel.contains('\\') {
        return false;
    }
    let segs: Vec<&str> = rel
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    if segs.is_empty() {
        return false;
    }
    for seg in &segs {
        if *seg == ".."
            || is_denied_read_segment(seg)
            || seg
                .split('\\')
                .filter(|s| !s.is_empty())
                .any(is_denied_read_segment)
        {
            return false;
        }
    }
    let opened = root_handle.traverse_and_open_literal_regular_file_no_follow(&segs, |seg, _| {
        if is_denied_read_segment(seg)
            || seg
                .split('\\')
                .filter(|s| !s.is_empty())
                .any(is_denied_read_segment)
        {
            return Err(af_skill_bundle::SkillBundleError::rejected(
                "protected_dir",
                "Protected directory blocked",
            ));
        }
        Ok(())
    });
    let Ok((_file, meta)) = opened else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return false;
        }
    }
    true
}

async fn annotate_verified_read_paths(
    resolver: &FileReadPathResolver,
    files: &mut [Value],
    historical: bool,
) {
    let Some(session_root) = resolver.session_root.as_ref() else {
        return;
    };
    let candidates: Vec<(usize, String)> = files
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let raw = entry.get("path").and_then(Value::as_str)?;
            let rel = if historical {
                candidate_session_rel_for_historical_path(
                    resolver.repo_toplevel.as_deref(),
                    session_root,
                    raw,
                )?
            } else {
                let toplevel = resolver.repo_toplevel.as_deref()?;
                candidate_session_rel_for_repo_path(toplevel, &session_root.canon, raw)?
            };
            Some((idx, rel))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let root_canon = session_root.canon.clone();
    let root_id = session_root.id;
    let check_project = resolver.project_root_matches_session;
    let verified = tokio::task::spawn_blocking(move || {
        let Ok((root_handle, _)) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&root_canon)
        else {
            return Vec::new();
        };
        if root_handle.identity().ok() != Some(root_id) {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(candidates.len());
        for (idx, rel) in candidates {
            if can_open_regular_file_under_root(&root_handle, &rel) {
                let proj_ok = check_project && is_valid_project_viewer_rel_path(&rel);
                out.push((idx, rel, proj_ok));
            }
        }
        if !verify_pinned_dir_identity(&root_canon, root_id) {
            return Vec::new();
        }
        out
    })
    .await
    .unwrap_or_default();
    for (idx, rel, proj_ok) in verified {
        if let Some(obj) = files.get_mut(idx).and_then(Value::as_object_mut) {
            obj.insert("sessionPath".to_string(), Value::String(rel.clone()));
            if proj_ok {
                obj.insert("projectPath".to_string(), Value::String(rel));
            }
        }
    }
}

async fn historical_diff(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    body: &Value,
) -> Response<Full<Bytes>> {
    let turn_id = if body["kind"] == "turn" {
        let Some(id) = body["turnId"].as_str().filter(|id| !id.is_empty()) else {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "조회할 응답을 지정해 주세요.",
            );
        };
        Some(id)
    } else {
        None
    };
    let sid = session_id.to_owned();
    let tid = turn_id.map(str::to_owned);
    let target_turn_id = tid.clone();
    let (
        evidence,
        no_comment_policy,
        turns,
        risk_project,
        risk_repo_root,
        latest_chain,
        latest_non_check_turn_id,
        risk_lookup_error,
        session_record,
    ) = match run_db(ctx.db, move |db| {
        let evidence = db.historical_file_evidence(&sid, tid.as_deref())?;
        let (
            policy_on,
            turns,
            project,
            repo_root,
            latest_chain,
            latest_non_check_turn_id,
            lookup_error,
            session_record,
        ) = if evidence.is_some() {
            let mut lookup_error = false;
            let (project, repo_root, session_record) = match db.get_session(&sid) {
                Ok(sess) => {
                    let root = sess
                        .worktree_path
                        .as_deref()
                        .filter(|p| !p.trim().is_empty())
                        .map(PathBuf::from)
                        .or_else(|| {
                            (!sess.cwd.trim().is_empty()).then(|| PathBuf::from(&sess.cwd))
                        });
                    let proj = match sess.project_id.as_deref() {
                        Some(pid) => match db.get_project(pid) {
                            Ok(p) => Some(p),
                            Err(_) => {
                                lookup_error = true;
                                None
                            }
                        },
                        None => None,
                    };
                    let repo_root = root.or_else(|| proj.as_ref().map(|p| PathBuf::from(&p.path)));
                    (proj, repo_root, Some(sess))
                }
                Err(_) => {
                    lookup_error = true;
                    (None, None, None)
                }
            };
            let policy_on = project.as_ref().is_some_and(|p| p.no_comment_policy);
            let turns = load_diff_turns(db, &sid)?;
            let latest_chain =
                match db.get_latest_completion_check_chain_for_session(&sid, tid.as_deref()) {
                    Ok(chain) => chain,
                    Err(_) => {
                        lookup_error = true;
                        None
                    }
                };
            let latest_non_check_turn_id = if tid.is_none() {
                let excluded = latest_chain
                    .as_ref()
                    .map(|c| c.auto_turn_ids())
                    .unwrap_or_default();
                match db.list_turns(&sid) {
                    Ok(all) => crate::diff_risk_briefing::latest_non_check_turn_id(&all, &excluded),
                    Err(_) => {
                        lookup_error = true;
                        None
                    }
                }
            } else {
                None
            };
            (
                policy_on,
                turns,
                project,
                repo_root,
                latest_chain,
                latest_non_check_turn_id,
                lookup_error,
                session_record,
            )
        } else {
            (false, Vec::new(), None, None, None, None, false, None)
        };
        Ok((
            evidence,
            policy_on,
            turns,
            project,
            repo_root,
            latest_chain,
            latest_non_check_turn_id,
            lookup_error,
            session_record,
        ))
    })
    .await
    {
        Ok((
            Some(evidence),
            policy_on,
            turns,
            project,
            repo_root,
            latest_chain,
            latest_turn_id,
            lookup_error,
            session_record,
        )) => (
            evidence,
            policy_on,
            turns,
            project,
            repo_root,
            latest_chain,
            latest_turn_id,
            lookup_error,
            session_record,
        ),
        Ok((None, _, _, _, _, _, _, _, _)) => {
            let (code, message) = if turn_id.is_some() {
                (
                    "turn_file_evidence_unavailable",
                    "이 응답에는 저장된 파일 기록이 없습니다.",
                )
            } else {
                (
                    "session_file_evidence_unavailable",
                    "이 대화에는 저장된 파일 기록이 없습니다.",
                )
            };
            return ctx.err(StatusCode::CONFLICT, code, message);
        }
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let mut files: Vec<Value> = evidence["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(applied_diff_file)
        .collect();
    let input_truncated = evidence["truncated"] == true
        || evidence["files"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|record| record["state"] == "applied" && record["patchTruncated"] == true);
    let (risk_files, risk_incomplete) = extract_historical_risk_inputs(&evidence);
    let comment_policy = if no_comment_policy {
        crate::comment_policy::check_historical_diff(&files, input_truncated).await
    } else {
        None
    };
    let (git_toplevel, risk_repo_root) = match risk_repo_root {
        Some(root) => match crate::git_checkpoint::git_top_level(&root).await {
            Ok(top) => (Some(top.clone()), Some(top)),
            Err(_) => (None, Some(root)),
        },
        None => (None, None),
    };
    if let Some(sess) = session_record.as_ref() {
        let resolver = build_file_read_path_resolver(ctx, sess, git_toplevel).await;
        annotate_verified_read_paths(&resolver, &mut files, true).await;
    }
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
    let risk_briefing = crate::diff_risk_briefing::compute_risk_briefing_async(
        crate::diff_risk_briefing::RiskBriefingRequest {
            project: risk_project,
            data_dir: ctx.data_dir.to_path_buf(),
            is_owner,
            repo_root: risk_repo_root,
            files: risk_files,
            diff_incomplete: risk_incomplete,
            latest_chain,
            latest_non_check_turn_id,
            target_turn_id,
            current_code_fingerprint: None,
            enforce_code_fingerprint: false,
            lookup_error: risk_lookup_error,
        },
    )
    .await;
    let scope = match turn_id {
        Some(id) => json!({ "kind": "turn", "turnId": id }),
        None => json!({ "kind": "session" }),
    };
    let mut result = json!({ "scope": scope, "turns": turns, "source": "recordedEvidence" });
    result["files"] = Value::Array(files);
    result["fileEvidence"] = evidence;
    if let Some(report) = comment_policy
        && let Ok(val) = serde_json::to_value(&report)
    {
        result["commentPolicy"] = val;
    }
    if let Some(briefing) = risk_briefing
        && let Ok(val) = serde_json::to_value(&briefing)
    {
        result["riskBriefing"] = val;
    }
    json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
}

struct ProjectFolder {
    root: PathBuf,
    allowed: bool,
}

fn closest_folder<'a>(folders: &'a [ProjectFolder], path: &Path) -> Option<&'a ProjectFolder> {
    folders
        .iter()
        .filter(|folder| path.starts_with(&folder.root))
        .max_by_key(|folder| (folder.root.components().count(), folder.allowed))
}

async fn belongs_to_allowed_project(
    workdir: &Path,
    projects: Vec<(PathBuf, bool)>,
) -> std::io::Result<bool> {
    let mut folders = Vec::new();
    for (path, allowed) in projects {
        if path.is_absolute()
            && let Ok(root) = tokio::fs::canonicalize(&path).await
            && root.is_dir()
        {
            folders.push(ProjectFolder { root, allowed });
        }
    }
    let container = closest_folder(&folders, workdir);
    let Some(repository) = resolve_git_path(workdir, "--git-common-dir").await? else {
        return Ok(container.is_some_and(|folder| folder.allowed));
    };
    let work_tree = resolve_git_path(workdir, "--show-toplevel").await?;
    if let Some(folder) = container
        && work_tree.is_some()
        && work_tree == resolve_git_path(&folder.root, "--show-toplevel").await?
    {
        return Ok(folder.allowed);
    }
    let mut is_registered = false;
    let mut parents = Vec::new();
    for folder in &folders {
        let Some(found) = resolve_git_path(&folder.root, "--git-common-dir").await? else {
            continue;
        };
        if found == repository {
            if folder.allowed {
                let folder_top = resolve_git_path(&folder.root, "--show-toplevel").await?;
                let folder_is_subdir = folder_top.as_ref().is_some_and(|top| top != &folder.root);
                if folder_is_subdir
                    && work_tree.is_some()
                    && work_tree == folder_top
                    && !workdir.starts_with(&folder.root)
                {
                    is_registered = true;
                    continue;
                }
                return Ok(true);
            }
            is_registered = true;
        } else if repository.starts_with(&found) {
            parents.push(folder);
        }
    }
    if is_registered {
        return Ok(false);
    }
    let owner = container
        .filter(|folder| parents.iter().any(|parent| parent.root == folder.root))
        .or_else(|| parents.into_iter().max_by_key(|parent| parent.allowed))
        .or_else(|| closest_folder(&folders, &repository));
    Ok(owner.is_some_and(|folder| folder.allowed))
}

async fn load_phone_project_paths(
    ctx: &Batch3Context<'_>,
    project_id: &str,
) -> Result<Option<Vec<(PathBuf, bool)>>, Box<Response<Full<Bytes>>>> {
    if !crate::http_primitives::is_valid_mobile_scope(ctx.actor) {
        return Ok(None);
    }
    let scope = match ctx.as_batch1().recall_scope {
        Ok(RecallProjectScope::Unrestricted) => return Ok(None),
        Ok(scope) => scope,
        Err(err) => return Err(Box::new(err.into_response(ctx.csp_host, ctx.skip_csp))),
    };
    let id = project_id.to_string();
    let projects = match run_db(ctx.db, move |db| {
        let session_project = if id.is_empty() {
            None
        } else {
            Some(db.get_project(&id)?)
        };
        let active_projects = db.list_projects(false)?;
        let is_allowed = scope.project_filter(db)?;
        Ok(session_project
            .into_iter()
            .chain(active_projects)
            .map(|project| (PathBuf::from(&project.path), is_allowed(&project.id)))
            .collect::<Vec<_>>())
    })
    .await
    {
        Ok(found) => found,
        Err(err) => return Err(Box::new(db_error_response(err, &ctx.as_batch1()))),
    };
    Ok(Some(projects))
}

async fn within_allowed_monorepo_prefix(
    workdir: &Path,
    workdir_prefix: &str,
    projects: Vec<(PathBuf, bool)>,
) -> std::io::Result<bool> {
    let Some(repository) = resolve_git_path(workdir, "--git-common-dir").await? else {
        return Ok(false);
    };
    let work_tree = resolve_git_path(workdir, "--show-toplevel").await?;
    let mut saw_allowed_same_repo = false;
    for (path, allowed) in projects {
        if !allowed || !path.is_absolute() {
            continue;
        }
        let Ok(root) = tokio::fs::canonicalize(&path).await else {
            continue;
        };
        if !root.is_dir() {
            continue;
        }
        let Some(found) = resolve_git_path(&root, "--git-common-dir").await? else {
            continue;
        };
        if found != repository {
            continue;
        }
        saw_allowed_same_repo = true;
        let folder_top = resolve_git_path(&root, "--show-toplevel").await?;
        let Some(top) = folder_top else {
            continue;
        };
        if top == root {
            return Ok(true);
        }
        let Ok(rel) = root.strip_prefix(&top) else {
            continue;
        };
        let folder_prefix = format!("{}/", rel.to_string_lossy().trim_matches('/'));
        if folder_prefix == "/" {
            return Ok(true);
        }
        if !workdir_prefix.is_empty() && workdir_prefix.starts_with(&folder_prefix) {
            if work_tree.as_ref() == Some(&top) && !workdir.starts_with(&root) {
                continue;
            }
            return Ok(true);
        }
    }
    Ok(!saw_allowed_same_repo)
}

async fn refuse_scoped_diff_monorepo_escape(
    ctx: &Batch3Context<'_>,
    project_id: &str,
    workdir: &Path,
    workdir_prefix: &str,
) -> Option<Response<Full<Bytes>>> {
    let projects = match load_phone_project_paths(ctx, project_id).await {
        Ok(Some(found)) => found,
        Ok(None) => return None,
        Err(resp) => return Some(*resp),
    };
    match within_allowed_monorepo_prefix(workdir, workdir_prefix, projects).await {
        Ok(true) => None,
        Ok(false) => Some(ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session works outside the allowed project directory.",
        )),
        Err(err) => Some(ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_repository_check_failed",
            &err.to_string(),
        )),
    }
}

async fn refuse_phone_outside_folder(
    ctx: &Batch3Context<'_>,
    project_id: &str,
    workdir: &Path,
) -> Option<Response<Full<Bytes>>> {
    let projects = match load_phone_project_paths(ctx, project_id).await {
        Ok(Some(found)) => found,
        Ok(None) => return None,
        Err(resp) => return Some(*resp),
    };
    match belongs_to_allowed_project(workdir, projects).await {
        Ok(true) => None,
        Ok(false) => Some(ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session works outside the projects this device may change.",
        )),
        Err(err) => Some(ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_repository_check_failed",
            &err.to_string(),
        )),
    }
}

fn resolve_diff_repo_prefix_from_output(
    output: Result<std::process::Output, String>,
    is_scoped_mobile: bool,
) -> Result<(String, bool), (StatusCode, &'static str, String)> {
    match output {
        Ok(o) if o.status.success() => match String::from_utf8(o.stdout) {
            Ok(raw) => {
                let prefix = raw.trim_end_matches(&['\n', '\r'][..]).to_string();
                let scope_to_workdir = is_scoped_mobile && !prefix.is_empty();
                Ok((prefix, scope_to_workdir))
            }
            Err(err) if is_scoped_mobile => Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "git_prefix_failed",
                format!("Failed to decode git prefix: {err}"),
            )),
            Err(_) => Ok((String::new(), false)),
        },
        Ok(o) if is_scoped_mobile => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "git_prefix_failed",
            String::from_utf8_lossy(&o.stderr).trim().to_string(),
        )),
        Err(msg) if is_scoped_mobile => {
            Err((StatusCode::INTERNAL_SERVER_ERROR, "git_prefix_failed", msg))
        }
        _ => Ok((String::new(), false)),
    }
}

async fn resolve_compare_target_session(
    ctx: &Batch3Context<'_>,
    body: &Value,
) -> Result<
    (
        af_desk_db::models::SessionRecord,
        Vec<af_desk_db::derived_sessions::CheckpointRecord>,
    ),
    Box<Response<Full<Bytes>>>,
> {
    let Some(other_id) = body
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return Err(Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "비교할 대화를 지정해 주세요.",
        )));
    };
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let is_restricted = scope.is_restricted();
    let other_id_db = other_id.clone();
    let lookup = run_db(ctx.db, move |db| {
        let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
        let binding =
            crate::mobile_project_scope::session_binding(db, &aliases, &scope, &other_id_db)?;
        if binding == crate::mobile_project_scope::Binding::Missing
            || (is_restricted && binding != crate::mobile_project_scope::Binding::Visible)
        {
            return Ok(None);
        }
        let other = db.get_session(&other_id_db)?;
        let checkpoints = db.list_session_checkpoints(&other_id_db)?;
        Ok(Some((other, checkpoints)))
    })
    .await;
    match lookup {
        Ok(Some(found)) => Ok(found),
        Ok(None) => Err(Box::new(ctx.err(
            StatusCode::NOT_FOUND,
            "session_not_found",
            &format!("No such session {other_id}"),
        ))),
        Err(err) => Err(Box::new(db_error_response(err, &ctx.as_batch1()))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DotGitEntry {
    Dir(af_skill_bundle::fs_no_follow::DirIdentity),
    GitFile {
        id: af_skill_bundle::fs_no_follow::DirIdentity,
        target: PathBuf,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CommonDirEntry {
    Absent,
    File {
        id: af_skill_bundle::fs_no_follow::DirIdentity,
        target: PathBuf,
    },
}

#[derive(Debug)]
enum PinnedGitError {
    Changed(String),
    CommandFailed(String),
}

impl PinnedGitError {
    fn into_diff_response(self, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
        match self {
            Self::Changed(msg) => ctx.err(StatusCode::FORBIDDEN, "project_forbidden", &msg),
            Self::CommandFailed(msg) => {
                ctx.err(StatusCode::INTERNAL_SERVER_ERROR, "git_diff_failed", &msg)
            }
        }
    }
}

#[derive(Debug)]
enum PinnedGitInitError {
    NotARepo,
    Changed(String),
}

#[derive(Debug, Clone)]
struct PinnedGitSnapshot {
    workdir: PathBuf,
    workdir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    toplevel: PathBuf,
    toplevel_id: af_skill_bundle::fs_no_follow::DirIdentity,
    git_dir: PathBuf,
    git_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    git_common_dir: PathBuf,
    git_common_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    dot_git: DotGitEntry,
    common_dir: CommonDirEntry,
    repo_prefix: String,
}

struct PinnedGitBoundary {
    workdir: PathBuf,
    workdir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    workdir_handle: af_skill_bundle::fs_no_follow::PinnedDirHandle,
    toplevel: PathBuf,
    toplevel_id: af_skill_bundle::fs_no_follow::DirIdentity,
    toplevel_handle: af_skill_bundle::fs_no_follow::PinnedDirHandle,
    git_dir: PathBuf,
    git_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    _git_dir_handle: af_skill_bundle::fs_no_follow::PinnedDirHandle,
    git_common_dir: PathBuf,
    git_common_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
    _git_common_dir_handle: af_skill_bundle::fs_no_follow::PinnedDirHandle,
    dot_git: DotGitEntry,
    common_dir: CommonDirEntry,
    repo_prefix: String,
    git_dir_arg: String,
    work_tree_arg: String,
    git_common_dir_env: String,
}

fn file_identity_from_metadata(meta: &fs::Metadata) -> af_skill_bundle::fs_no_follow::DirIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        af_skill_bundle::fs_no_follow::DirIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        af_skill_bundle::fs_no_follow::DirIdentity { dev: 0, ino: 0 }
    }
}

fn inspect_dot_git_entry(
    toplevel: &Path,
    toplevel_handle: &af_skill_bundle::fs_no_follow::PinnedDirHandle,
    expected_git_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
) -> Option<DotGitEntry> {
    if let Ok(dot_git_dir) = toplevel_handle.open_child_dir_no_follow(".git") {
        let id = dot_git_dir.identity().ok()?;
        return (id == expected_git_dir_id).then_some(DotGitEntry::Dir(id));
    }
    let (mut file, meta) = toplevel_handle
        .open_child_regular_file_no_follow(".git")
        .ok()?;
    const MAX_GITFILE_BYTES: u64 = 4096;
    if meta.len() > MAX_GITFILE_BYTES {
        return None;
    }
    use std::io::Read;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut file)
        .take(MAX_GITFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_GITFILE_BYTES {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    let raw_target = text
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("gitdir: ")?;
    if raw_target.is_empty() || raw_target.contains('\0') {
        return None;
    }
    let target_path = Path::new(raw_target);
    let candidate = if target_path.is_absolute() {
        target_path.to_path_buf()
    } else {
        let joined = toplevel.join(target_path);
        fs::canonicalize(&joined).ok()?
    };
    let (target_handle, resolved) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&candidate).ok()?;
    let resolved_id = target_handle.identity().ok()?;
    if resolved_id != expected_git_dir_id {
        return None;
    }
    Some(DotGitEntry::GitFile {
        id: file_identity_from_metadata(&meta),
        target: resolved,
    })
}

fn inspect_common_dir_entry(
    git_dir: &Path,
    git_dir_handle: &af_skill_bundle::fs_no_follow::PinnedDirHandle,
    expected_common_dir_id: af_skill_bundle::fs_no_follow::DirIdentity,
) -> Option<CommonDirEntry> {
    let (mut file, meta) = match git_dir_handle.open_child_regular_file_no_follow("commondir") {
        Ok(pair) => pair,
        Err(af_skill_bundle::SkillBundleError::Io(err))
            if err.kind() == std::io::ErrorKind::NotFound =>
        {
            return Some(CommonDirEntry::Absent);
        }
        Err(_) => return None,
    };
    const MAX_COMMONDIR_BYTES: u64 = 4096;
    if meta.len() > MAX_COMMONDIR_BYTES {
        return None;
    }
    use std::io::Read;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut file)
        .take(MAX_COMMONDIR_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_COMMONDIR_BYTES {
        return None;
    }
    let raw_target = std::str::from_utf8(&bytes)
        .ok()?
        .trim_end_matches(['\r', '\n']);
    if raw_target.is_empty() || raw_target.contains('\0') {
        return None;
    }
    let target_path = Path::new(raw_target);
    let candidate = if target_path.is_absolute() {
        target_path.to_path_buf()
    } else {
        fs::canonicalize(git_dir.join(target_path)).ok()?
    };
    let (target_handle, resolved) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&candidate).ok()?;
    let resolved_id = target_handle.identity().ok()?;
    if resolved_id != expected_common_dir_id {
        return None;
    }
    Some(CommonDirEntry::File {
        id: file_identity_from_metadata(&meta),
        target: resolved,
    })
}

fn verify_pinned_git_snapshot(snapshot: &PinnedGitSnapshot) -> bool {
    if !verify_pinned_dir_identity(&snapshot.workdir, snapshot.workdir_id)
        || !verify_pinned_dir_identity(&snapshot.toplevel, snapshot.toplevel_id)
        || !verify_pinned_dir_identity(&snapshot.git_dir, snapshot.git_dir_id)
        || !verify_pinned_dir_identity(&snapshot.git_common_dir, snapshot.git_common_dir_id)
    {
        return false;
    }
    let Ok((toplevel_reopened, _)) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&snapshot.toplevel)
    else {
        return false;
    };
    if inspect_dot_git_entry(&snapshot.toplevel, &toplevel_reopened, snapshot.git_dir_id).as_ref()
        != Some(&snapshot.dot_git)
    {
        return false;
    }
    let Ok((git_dir_reopened, _)) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&snapshot.git_dir)
    else {
        return false;
    };
    if inspect_common_dir_entry(
        &snapshot.git_dir,
        &git_dir_reopened,
        snapshot.git_common_dir_id,
    )
    .as_ref()
        != Some(&snapshot.common_dir)
    {
        return false;
    }
    if !snapshot.repo_prefix.is_empty()
        && !verify_pinned_dir_identity(
            &snapshot.toplevel.join(&snapshot.repo_prefix),
            snapshot.workdir_id,
        )
    {
        return false;
    }
    true
}

impl PinnedGitBoundary {
    fn snapshot(&self) -> PinnedGitSnapshot {
        PinnedGitSnapshot {
            workdir: self.workdir.clone(),
            workdir_id: self.workdir_id,
            toplevel: self.toplevel.clone(),
            toplevel_id: self.toplevel_id,
            git_dir: self.git_dir.clone(),
            git_dir_id: self.git_dir_id,
            git_common_dir: self.git_common_dir.clone(),
            git_common_dir_id: self.git_common_dir_id,
            dot_git: self.dot_git.clone(),
            common_dir: self.common_dir.clone(),
            repo_prefix: self.repo_prefix.clone(),
        }
    }

    fn try_clone_workdir_handle(
        &self,
    ) -> Result<af_skill_bundle::fs_no_follow::PinnedDirHandle, PinnedGitError> {
        self.workdir_handle.try_clone_cloexec().map_err(|_| {
            PinnedGitError::Changed("Session working directory could not be verified.".to_string())
        })
    }

    fn try_clone_toplevel_handle(
        &self,
    ) -> Result<af_skill_bundle::fs_no_follow::PinnedDirHandle, PinnedGitError> {
        self.toplevel_handle.try_clone_cloexec().map_err(|_| {
            PinnedGitError::Changed("Session working directory could not be verified.".to_string())
        })
    }

    async fn verify(&self) -> Result<(), PinnedGitError> {
        let snapshot = self.snapshot();
        let unchanged = tokio::task::spawn_blocking(move || verify_pinned_git_snapshot(&snapshot))
            .await
            .unwrap_or(false);
        if unchanged {
            Ok(())
        } else {
            Err(PinnedGitError::Changed(
                "Session working directory changed during request.".to_string(),
            ))
        }
    }

    async fn open_and_verify(
        workdir: PathBuf,
        workdir_handle: af_skill_bundle::fs_no_follow::PinnedDirHandle,
    ) -> Result<Self, PinnedGitInitError> {
        let workdir_id = workdir_handle.identity().map_err(|_| {
            PinnedGitInitError::Changed(
                "Session working directory could not be verified.".to_string(),
            )
        })?;
        let pre_path = workdir.clone();
        if !tokio::task::spawn_blocking(move || verify_pinned_dir_identity(&pre_path, workdir_id))
            .await
            .unwrap_or(false)
        {
            return Err(PinnedGitInitError::Changed(
                "Session working directory changed during request.".to_string(),
            ));
        }
        let rev_out = run_git_readonly(
            &workdir,
            &[
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "rev-parse",
                "--is-inside-work-tree",
                "--show-toplevel",
                "--show-prefix",
                "--path-format=absolute",
                "--git-dir",
                "--git-common-dir",
            ],
        )
        .await;
        let post_path = workdir.clone();
        if !tokio::task::spawn_blocking(move || verify_pinned_dir_identity(&post_path, workdir_id))
            .await
            .unwrap_or(false)
        {
            return Err(PinnedGitInitError::Changed(
                "Session working directory changed during request.".to_string(),
            ));
        }
        let out = match rev_out {
            Ok(o) if o.status.success() => o,
            _ => return Err(PinnedGitInitError::NotARepo),
        };
        let stdout = String::from_utf8(out.stdout).map_err(|_| PinnedGitInitError::NotARepo)?;
        let mut lines = stdout.lines();
        let Some("true") = lines.next() else {
            return Err(PinnedGitInitError::NotARepo);
        };
        let Some(toplevel_raw) = lines.next() else {
            return Err(PinnedGitInitError::NotARepo);
        };
        let Some(prefix_raw) = lines.next() else {
            return Err(PinnedGitInitError::NotARepo);
        };
        let Some(git_dir_raw) = lines.next() else {
            return Err(PinnedGitInitError::NotARepo);
        };
        let Some(git_common_dir_raw) = lines.next() else {
            return Err(PinnedGitInitError::NotARepo);
        };
        let repo_prefix = prefix_raw.to_string();
        let toplevel_path = PathBuf::from(toplevel_raw);
        let git_dir_path = PathBuf::from(git_dir_raw);
        let git_common_dir_path = PathBuf::from(git_common_dir_raw);
        if !toplevel_path.is_absolute()
            || !git_dir_path.is_absolute()
            || !git_common_dir_path.is_absolute()
        {
            return Err(PinnedGitInitError::Changed(
                "Session git boundary could not be verified.".to_string(),
            ));
        }
        let prefix_for_verify = repo_prefix.clone();
        let pinned_handles = tokio::task::spawn_blocking(move || {
            let (toplevel_handle, toplevel) =
                af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&toplevel_path)
                    .ok()?;
            let toplevel_id = toplevel_handle.identity().ok()?;
            let (git_dir_handle, git_dir) =
                af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&git_dir_path)
                    .ok()?;
            let git_dir_id = git_dir_handle.identity().ok()?;
            let (git_common_dir_handle, git_common_dir) =
                af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(
                    &git_common_dir_path,
                )
                .ok()?;
            let git_common_dir_id = git_common_dir_handle.identity().ok()?;
            let dot_git = inspect_dot_git_entry(&toplevel, &toplevel_handle, git_dir_id)?;
            let common_dir =
                inspect_common_dir_entry(&git_dir, &git_dir_handle, git_common_dir_id)?;
            if prefix_for_verify.is_empty() {
                if toplevel_id != workdir_id {
                    return None;
                }
            } else if !verify_pinned_dir_identity(&toplevel.join(&prefix_for_verify), workdir_id) {
                return None;
            }
            let git_dir_str = git_dir.to_str()?.to_string();
            let toplevel_str = toplevel.to_str()?.to_string();
            let git_common_dir_env = git_common_dir.to_str()?.to_string();
            Some((
                toplevel,
                toplevel_id,
                toplevel_handle,
                git_dir,
                git_dir_id,
                git_dir_handle,
                git_common_dir,
                git_common_dir_id,
                git_common_dir_handle,
                dot_git,
                common_dir,
                format!("--git-dir={git_dir_str}"),
                format!("--work-tree={toplevel_str}"),
                git_common_dir_env,
            ))
        })
        .await
        .ok()
        .flatten();
        let Some((
            toplevel,
            toplevel_id,
            toplevel_handle,
            git_dir,
            git_dir_id,
            git_dir_handle,
            git_common_dir,
            git_common_dir_id,
            git_common_dir_handle,
            dot_git,
            common_dir,
            git_dir_arg,
            work_tree_arg,
            git_common_dir_env,
        )) = pinned_handles
        else {
            return Err(PinnedGitInitError::Changed(
                "Session git boundary could not be verified.".to_string(),
            ));
        };
        Ok(Self {
            workdir,
            workdir_id,
            workdir_handle,
            toplevel,
            toplevel_id,
            toplevel_handle,
            git_dir,
            git_dir_id,
            _git_dir_handle: git_dir_handle,
            git_common_dir,
            git_common_dir_id,
            _git_common_dir_handle: git_common_dir_handle,
            dot_git,
            common_dir,
            repo_prefix,
            git_dir_arg,
            work_tree_arg,
            git_common_dir_env,
        })
    }

    fn build_repo_args<'a>(&'a self, args: &'a [&'a str]) -> Vec<&'a str> {
        let mut full = Vec::with_capacity(args.len() + 6);
        full.push(self.git_dir_arg.as_str());
        full.push(self.work_tree_arg.as_str());
        full.push("-c");
        full.push("core.fsmonitor=false");
        full.push("-c");
        full.push("core.hooksPath=/dev/null");
        full.extend_from_slice(args);
        full
    }

    fn build_repo_envs<'a>(&'a self, extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let mut full = Vec::with_capacity(extra.len() + 1);
        full.extend_from_slice(extra);
        full.push(("GIT_COMMON_DIR", self.git_common_dir_env.as_str()));
        full
    }

    async fn run_readonly(&self, args: &[&str]) -> Result<std::process::Output, PinnedGitError> {
        self.run_readonly_in(&self.workdir, args).await
    }

    async fn run_readonly_in(
        &self,
        cwd: &Path,
        args: &[&str],
    ) -> Result<std::process::Output, PinnedGitError> {
        self.verify().await?;
        let full_args = self.build_repo_args(args);
        let full_envs = self.build_repo_envs(&[]);
        let result = run_git_with_timeout_and_stdin(
            cwd,
            &full_args,
            &full_envs,
            true,
            GIT_COMMAND_TIMEOUT,
            None,
        )
        .await
        .map_err(PinnedGitError::CommandFailed);
        self.verify().await?;
        result
    }

    async fn run_readonly_capped(
        &self,
        args: &[&str],
        envs: &[(&str, &str)],
        max_stdout_bytes: usize,
    ) -> Result<CappedGitOutput, PinnedGitError> {
        self.verify().await?;
        let full_args = self.build_repo_args(args);
        let full_envs = self.build_repo_envs(envs);
        let result =
            run_git_readonly_capped(&self.workdir, &full_args, &full_envs, max_stdout_bytes)
                .await
                .map_err(PinnedGitError::CommandFailed);
        self.verify().await?;
        result
    }

    async fn run_readonly_bounded_stdout(
        &self,
        args: &[&str],
        max_stdout_bytes: usize,
    ) -> Result<Option<std::process::Output>, PinnedGitError> {
        self.verify().await?;
        let full_args = self.build_repo_args(args);
        let full_envs = self.build_repo_envs(&[]);
        let result = run_git_readonly_bounded_stdout(
            &self.workdir,
            &full_args,
            &full_envs,
            max_stdout_bytes,
        )
        .await
        .map_err(PinnedGitError::CommandFailed);
        self.verify().await?;
        result
    }

    async fn run_stdin(
        &self,
        args: &[&str],
        stdin_bytes: Vec<u8>,
    ) -> Result<std::process::Output, PinnedGitError> {
        self.verify().await?;
        let full_args = self.build_repo_args(args);
        let full_envs = self.build_repo_envs(&[]);
        let result = run_git_with_timeout_and_stdin(
            &self.workdir,
            &full_args,
            &full_envs,
            true,
            GIT_COMMAND_TIMEOUT,
            Some(stdin_bytes),
        )
        .await
        .map_err(PinnedGitError::CommandFailed);
        self.verify().await?;
        result
    }

    async fn run_no_index(&self, args: &[&str]) -> Result<std::process::Output, PinnedGitError> {
        self.verify().await?;
        let mut full_args = Vec::with_capacity(args.len() + 4);
        full_args.push("-c");
        full_args.push("core.fsmonitor=false");
        full_args.push("-c");
        full_args.push("core.hooksPath=/dev/null");
        full_args.extend_from_slice(args);
        let result = run_git_readonly(&self.workdir, &full_args)
            .await
            .map_err(PinnedGitError::CommandFailed);
        self.verify().await?;
        result
    }
}

fn verify_pinned_dir_identity(
    path: &Path,
    expected: af_skill_bundle::fs_no_follow::DirIdentity,
) -> bool {
    let Ok((reopened, _)) = af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(path)
    else {
        return false;
    };
    reopened.identity().is_ok_and(|current| current == expected)
}

async fn resolve_compare_target_commit(
    ctx: &Batch3Context<'_>,
    session: &af_desk_db::models::SessionRecord,
    boundary: &PinnedGitBoundary,
    other: &af_desk_db::models::SessionRecord,
    checkpoints: &[af_desk_db::derived_sessions::CheckpointRecord],
) -> Result<(String, Value), Box<Response<Full<Bytes>>>> {
    if session.project_id.is_none() || other.project_id != session.project_id {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "different_project",
            "같은 프로젝트의 대화와만 비교할 수 있습니다.",
        )));
    }
    if other.runner_id != session.runner_id {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "different_runner",
            "같은 실행기의 대화와만 비교할 수 있습니다.",
        )));
    }
    if crate::http_primitives::is_valid_mobile_scope(ctx.actor) {
        match ctx.as_batch1().recall_scope {
            Ok(RecallProjectScope::Unrestricted) => {}
            Err(err) => return Err(Box::new(err.into_response(ctx.csp_host, ctx.skip_csp))),
            Ok(_) => {
                let other_raw = match crate::session_runner::resolve_effective_session_cwd(
                    ctx.db,
                    ctx.data_dir,
                    other,
                )
                .await
                {
                    Ok(raw) => PathBuf::from(raw),
                    Err(_) => {
                        return Err(Box::new(ctx.err(
                            StatusCode::FORBIDDEN,
                            "project_forbidden",
                            "비교할 대화의 작업 폴더를 확인할 수 없습니다.",
                        )));
                    }
                };
                let other_canon = match tokio::fs::canonicalize(&other_raw).await {
                    Ok(canon) if canon.is_dir() => canon,
                    _ => {
                        return Err(Box::new(ctx.err(
                            StatusCode::FORBIDDEN,
                            "project_forbidden",
                            "비교할 대화의 작업 폴더를 확인할 수 없습니다.",
                        )));
                    }
                };
                let other_owned = other_canon.clone();
                let (other_resolved, other_handle) = match tokio::task::spawn_blocking(move || {
                    let (handle, resolved) =
                        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(
                            &other_owned,
                        )
                        .ok()?;
                    Some((resolved, handle))
                })
                .await
                {
                    Ok(Some(pair)) => pair,
                    _ => {
                        return Err(Box::new(ctx.err(
                            StatusCode::FORBIDDEN,
                            "project_forbidden",
                            "비교할 대화의 작업 폴더를 확인할 수 없습니다.",
                        )));
                    }
                };
                if let Some(refusal) = refuse_phone_outside_folder(
                    ctx,
                    other.project_id.as_deref().unwrap_or_default(),
                    &other_resolved,
                )
                .await
                {
                    return Err(Box::new(refusal));
                }
                let other_boundary =
                    match PinnedGitBoundary::open_and_verify(other_resolved, other_handle).await {
                        Ok(b) => b,
                        Err(PinnedGitInitError::NotARepo) => {
                            return Err(Box::new(ctx.err(
                                StatusCode::FORBIDDEN,
                                "project_forbidden",
                                "비교할 대화의 작업 폴더를 확인할 수 없습니다.",
                            )));
                        }
                        Err(PinnedGitInitError::Changed(msg)) => {
                            return Err(Box::new(ctx.err(
                                StatusCode::FORBIDDEN,
                                "project_forbidden",
                                &msg,
                            )));
                        }
                    };
                let (other_prefix, _) = match resolve_diff_repo_prefix_from_output(
                    Ok(std::process::Output {
                        status: {
                            #[cfg(unix)]
                            {
                                use std::os::unix::process::ExitStatusExt;
                                std::process::ExitStatus::from_raw(0)
                            }
                            #[cfg(not(unix))]
                            {
                                return Err(Box::new(ctx.err(
                                    StatusCode::FORBIDDEN,
                                    "project_forbidden",
                                    "비교할 대화의 작업 폴더를 확인할 수 없습니다.",
                                )));
                            }
                        },
                        stdout: other_boundary.repo_prefix.as_bytes().to_vec(),
                        stderr: Vec::new(),
                    }),
                    true,
                ) {
                    Ok(resolved) => resolved,
                    Err((status, code, msg)) => return Err(Box::new(ctx.err(status, code, &msg))),
                };
                if let Some(refusal) = refuse_scoped_diff_monorepo_escape(
                    ctx,
                    other.project_id.as_deref().unwrap_or_default(),
                    &other_boundary.workdir,
                    &other_prefix,
                )
                .await
                {
                    return Err(Box::new(refusal));
                }
                if let Err(err) = other_boundary.verify().await {
                    return Err(Box::new(err.into_diff_response(ctx)));
                }
            }
        }
    }
    let Some(latest_cp) = checkpoints.last() else {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "no_checkpoints",
            "비교할 대화에 저장된 체크포인트가 없습니다.",
        )));
    };
    let resolve_pinned_commit = |rev: &str| {
        let target = format!("{rev}^{{commit}}");
        async move {
            match boundary
                .run_readonly(&["rev-parse", "--verify", "--quiet", &target])
                .await
            {
                Ok(out) if out.status.success() => {
                    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    Ok((!sha.is_empty()).then_some(sha))
                }
                Ok(_) => Ok(None),
                Err(err @ PinnedGitError::Changed(_)) => Err(err),
                Err(PinnedGitError::CommandFailed(_)) => Ok(None),
            }
        }
    };
    let stored_commit = latest_cp.commit.trim();
    let ref_sha = if is_safe_git_ref(&latest_cp.ref_name) {
        match resolve_pinned_commit(&latest_cp.ref_name).await {
            Ok(sha) => sha,
            Err(err) => return Err(Box::new(err.into_diff_response(ctx))),
        }
    } else {
        None
    };
    let commit_sha = if !stored_commit.is_empty() {
        if !is_safe_git_ref(stored_commit) {
            return Err(Box::new(ctx.err(
                StatusCode::NOT_FOUND,
                "checkpoint_not_found",
                "비교할 대화의 체크포인트 커밋을 저장소에서 찾을 수 없습니다.",
            )));
        }
        let stored_sha = match resolve_pinned_commit(stored_commit).await {
            Ok(Some(sha)) => sha,
            Ok(None) => {
                return Err(Box::new(ctx.err(
                    StatusCode::NOT_FOUND,
                    "checkpoint_not_found",
                    "비교할 대화의 체크포인트 커밋을 저장소에서 찾을 수 없습니다.",
                )));
            }
            Err(err) => return Err(Box::new(err.into_diff_response(ctx))),
        };
        if let Some(resolved_ref_sha) = ref_sha
            && resolved_ref_sha != stored_sha
        {
            return Err(Box::new(ctx.err(
                StatusCode::CONFLICT,
                "checkpoint_ref_mismatch",
                "체크포인트 참조가 저장된 커밋과 일치하지 않습니다.",
            )));
        }
        stored_sha
    } else if let Some(resolved_ref_sha) = ref_sha {
        resolved_ref_sha
    } else {
        return Err(Box::new(ctx.err(
            StatusCode::NOT_FOUND,
            "checkpoint_not_found",
            "비교할 대화의 체크포인트 커밋을 저장소에서 찾을 수 없습니다.",
        )));
    };
    let against = json!({
        "sessionId": other.id,
        "index": latest_cp.index,
        "at": latest_cp.created_at,
    });
    Ok((commit_sha, against))
}

async fn is_allowed_scoped_from_ref(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    from_ref: &str,
) -> Result<bool, Box<Response<Full<Bytes>>>> {
    if !crate::routes_batch3::request_read_scope(ctx).is_restricted() {
        return Ok(true);
    }
    if from_ref == "HEAD" || crate::git_checkpoint::is_session_checkpoint_ref(session_id, from_ref)
    {
        return Ok(true);
    }
    let sid = session_id.to_string();
    let target = from_ref.to_string();
    match run_db(ctx.db, move |db| {
        Ok(db
            .list_session_checkpoints(&sid)?
            .into_iter()
            .any(|cp| cp.ref_name == target))
    })
    .await
    {
        Ok(allowed) => Ok(allowed),
        Err(err) => Err(Box::new(db_error_response(err, &ctx.as_batch1()))),
    }
}

fn rewrite_no_index_patch(rel: &str, raw_patch: &str) -> (String, usize, usize, bool) {
    let mut out = String::new();
    let mut in_hunk = false;
    let mut binary = false;
    let mut additions = 0usize;
    let mut deletions = 0usize;
    for (idx, line) in raw_patch.lines().enumerate() {
        if idx == 0 && line.starts_with("diff --git ") {
            out.push_str(&format!("diff --git a/{rel} b/{rel}\n"));
            continue;
        }
        if !in_hunk && line.starts_with("Binary files ") {
            out.push_str(&format!("Binary files a/{rel} and b/{rel} differ\n"));
            binary = true;
            continue;
        }
        if !in_hunk && line.starts_with("--- ") {
            out.push_str(&format!("--- a/{rel}\n"));
            continue;
        }
        if !in_hunk && line.starts_with("+++ ") {
            out.push_str(&format!("+++ b/{rel}\n"));
            continue;
        }
        if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk {
            if line.starts_with('+') {
                additions += 1;
            } else if line.starts_with('-') {
                deletions += 1;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, additions, deletions, binary)
}

fn parse_no_index_numstat(raw: &[u8]) -> Option<(usize, usize, bool)> {
    let first = raw.split(|b| *b == 0).find(|part| !part.is_empty())?;
    let text = std::str::from_utf8(first).ok()?;
    let mut parts = text.splitn(3, '\t');
    let add_str = parts.next()?;
    let del_str = parts.next()?;
    if add_str == "-" || del_str == "-" {
        return Some((0, 0, true));
    }
    let additions = add_str.parse::<usize>().ok()?;
    let deletions = del_str.parse::<usize>().ok()?;
    Some((additions, deletions, false))
}

fn parse_ls_tree_blobs_z(raw: &[u8]) -> std::collections::HashMap<String, (String, u64)> {
    let mut map = std::collections::HashMap::new();
    for entry in raw.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Ok(text) = std::str::from_utf8(entry) else {
            continue;
        };
        let Some((meta, path)) = text.split_once('\t') else {
            continue;
        };
        let mut parts = meta.split_whitespace();
        let Some(mode) = parts.next() else {
            continue;
        };
        if !matches!(mode, "100644" | "100755") {
            continue;
        }
        let Some(kind) = parts.next() else {
            continue;
        };
        let Some(oid) = parts.next() else {
            continue;
        };
        let Some(size_str) = parts.next() else {
            continue;
        };
        if kind != "blob" {
            continue;
        }
        if let Ok(size) = size_str.parse::<u64>() {
            map.insert(path.to_string(), (oid.to_string(), size));
        }
    }
    map
}

enum LocalCompareRead {
    Bytes(Vec<u8>),
    Oversized,
}

struct CompareReconcileContext<'a> {
    boundary: &'a PinnedGitBoundary,
    use_toplevel: bool,
    target_ref: &'a str,
    track_policy_truncation: bool,
}

#[cfg(test)]
async fn reconcile_compare_untracked_files(
    rc: CompareReconcileContext<'_>,
    diff_text: &mut String,
    files: &mut Vec<Value>,
    patch_budget_used: &mut usize,
) -> Result<bool, PinnedGitError> {
    reconcile_compare_untracked_files_checked(rc, diff_text, files, patch_budget_used)
        .await
        .map(|(truncated, _)| truncated)
}

async fn reconcile_compare_untracked_files_checked(
    rc: CompareReconcileContext<'_>,
    diff_text: &mut String,
    files: &mut Vec<Value>,
    patch_budget_used: &mut usize,
) -> Result<(bool, bool), PinnedGitError> {
    let CompareReconcileContext {
        boundary,
        use_toplevel,
        target_ref,
        track_policy_truncation,
    } = rc;
    let (scan_dir, root_handle, repo_prefix) = if use_toplevel {
        (
            boundary.toplevel.as_path(),
            boundary.try_clone_toplevel_handle()?,
            "",
        )
    } else {
        (
            boundary.workdir.as_path(),
            boundary.try_clone_workdir_handle()?,
            boundary.repo_prefix.as_str(),
        )
    };
    let untracked_out = match boundary
        .run_readonly_in(
            scan_dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .await
    {
        Ok(out) => out,
        Err(err @ PinnedGitError::Changed(_)) => return Err(err),
        Err(PinnedGitError::CommandFailed(_)) => return Ok((false, true)),
    };
    if !untracked_out.status.success() {
        return Ok((false, true));
    }
    let mut listing_incomplete = untracked_out
        .stdout
        .split(|b| *b == 0)
        .any(|part| !part.is_empty() && std::str::from_utf8(part).is_err());
    let untracked: std::collections::HashMap<String, String> =
        parse_nul_utf8_paths(&untracked_out.stdout)
            .into_iter()
            .map(|local_rel| (format!("{repo_prefix}{local_rel}"), local_rel))
            .collect();
    if untracked.is_empty() {
        return Ok((false, listing_incomplete));
    }
    let mut reconcile_entries: Vec<(String, String)> = files
        .iter()
        .filter(|f| f.get("change").and_then(Value::as_str) == Some("delete"))
        .filter_map(|f| f.get("path").and_then(Value::as_str))
        .filter_map(|repo_rel| {
            let local_rel = untracked.get(repo_rel)?;
            is_safe_repo_rel_path(local_rel).then(|| (repo_rel.to_string(), local_rel.clone()))
        })
        .collect();
    if reconcile_entries.is_empty() {
        return Ok((false, listing_incomplete));
    }
    let mut truncated = false;
    let mut updates: std::collections::HashMap<String, Option<Value>> =
        std::collections::HashMap::new();
    if reconcile_entries.len() > MAX_COMPARE_RECONCILE_FILES {
        let overflow = reconcile_entries.split_off(MAX_COMPARE_RECONCILE_FILES);
        for (repo_rel, _) in overflow {
            if track_policy_truncation
                && af_adr_lint::lexer::Language::from_path(&repo_rel).is_some()
            {
                truncated = true;
            }
            updates.insert(
                repo_rel.clone(),
                Some(json!({
                    "path": repo_rel,
                    "change": "modify",
                    "additions": 0,
                    "deletions": 0,
                    "binary": true,
                    "patch": format!(
                        "diff --git a/{repo_rel} b/{repo_rel}\nComparison omitted (compare reconcile limit exceeded)\n"
                    ),
                })),
            );
        }
    }
    let tree_out = match boundary
        .run_readonly_in(
            scan_dir,
            &[
                "ls-tree",
                "-l",
                "-r",
                "-z",
                "--full-name",
                target_ref,
                "--",
                ".",
            ],
        )
        .await
    {
        Ok(out) => out,
        Err(err @ PinnedGitError::Changed(_)) => return Err(err),
        Err(PinnedGitError::CommandFailed(_)) => {
            apply_compare_updates(diff_text, files, &updates);
            return Ok((truncated, true));
        }
    };
    if !tree_out.status.success() {
        apply_compare_updates(diff_text, files, &updates);
        return Ok((truncated, true));
    }
    let tree_blobs = parse_ls_tree_blobs_z(&tree_out.stdout);
    let tmp_dir = crate::git_checkpoint::TempIndexDir::create("wb-compare").ok();
    for (repo_rel, local_rel) in reconcile_entries {
        let Some((cp_oid, cp_size)) = tree_blobs.get(&repo_rel) else {
            listing_incomplete = true;
            continue;
        };
        let Ok(root_clone) = root_handle.try_clone_cloexec() else {
            listing_incomplete = true;
            continue;
        };
        let cp_size_val = *cp_size;
        let local_rel_owned = local_rel.clone();
        let opened = tokio::task::spawn_blocking(move || {
            use std::io::Read;

            let (mut file, meta) =
                open_regular_under_root_no_follow(&root_clone, &local_rel_owned)?;
            if meta.len() > MAX_UNTRACKED_DIFF_FILE_BYTES as u64
                || cp_size_val > MAX_UNTRACKED_DIFF_FILE_BYTES as u64
            {
                return Some(LocalCompareRead::Oversized);
            }
            let mut buf =
                Vec::with_capacity(meta.len().min(MAX_UNTRACKED_DIFF_FILE_BYTES as u64) as usize);
            (&mut file)
                .take((MAX_UNTRACKED_DIFF_FILE_BYTES + 1) as u64)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() > MAX_UNTRACKED_DIFF_FILE_BYTES {
                return Some(LocalCompareRead::Oversized);
            }
            Some(LocalCompareRead::Bytes(buf))
        })
        .await
        .ok()
        .flatten();
        let Some(local_read) = opened else {
            listing_incomplete = true;
            continue;
        };
        let is_policy_lang =
            track_policy_truncation && af_adr_lint::lexer::Language::from_path(&repo_rel).is_some();
        let can_build_patch = *patch_budget_used < MAX_UNTRACKED_DIFF_FILES;
        let new_bytes = match local_read {
            LocalCompareRead::Oversized => {
                if is_policy_lang {
                    truncated = true;
                }
                let patch = if can_build_patch {
                    *patch_budget_used += 1;
                    format!(
                        "diff --git a/{repo_rel} b/{repo_rel}\nComparison omitted (file exceeds {} byte limit)\n",
                        MAX_UNTRACKED_DIFF_FILE_BYTES
                    )
                } else {
                    String::new()
                };
                updates.insert(
                    repo_rel.clone(),
                    Some(json!({
                        "path": repo_rel,
                        "change": "modify",
                        "additions": 0,
                        "deletions": 0,
                        "binary": true,
                        "patch": patch,
                    })),
                );
                continue;
            }
            LocalCompareRead::Bytes(bytes) => bytes,
        };
        if new_bytes.len() as u64 == cp_size_val
            && let Some(local_oid) = git_hash_blob_bytes_pinned(boundary, new_bytes.clone()).await?
            && local_oid == *cp_oid
        {
            updates.insert(repo_rel, None);
            continue;
        }
        let old_bytes = match git_show_blob_bytes_pinned(boundary, cp_oid, Some(cp_size_val))
            .await?
        {
            BlobReadOutcome::Bytes(bytes) => bytes,
            BlobReadOutcome::Oversized => {
                if is_policy_lang {
                    truncated = true;
                }
                let patch = if can_build_patch {
                    *patch_budget_used += 1;
                    format!(
                        "diff --git a/{repo_rel} b/{repo_rel}\nComparison omitted (file exceeds {} byte limit)\n",
                        MAX_UNTRACKED_DIFF_FILE_BYTES
                    )
                } else {
                    String::new()
                };
                updates.insert(
                    repo_rel.clone(),
                    Some(json!({
                        "path": repo_rel,
                        "change": "modify",
                        "additions": 0,
                        "deletions": 0,
                        "binary": true,
                        "patch": patch,
                    })),
                );
                continue;
            }
            BlobReadOutcome::Failed => {
                listing_incomplete = true;
                continue;
            }
        };
        if old_bytes == new_bytes {
            updates.insert(repo_rel, None);
            continue;
        }
        if old_bytes.contains(&0) || new_bytes.contains(&0) {
            let patch = if can_build_patch {
                *patch_budget_used += 1;
                format!(
                    "diff --git a/{repo_rel} b/{repo_rel}\nBinary files a/{repo_rel} and b/{repo_rel} differ\n"
                )
            } else {
                if is_policy_lang {
                    truncated = true;
                }
                String::new()
            };
            updates.insert(
                repo_rel.clone(),
                Some(json!({
                    "path": repo_rel,
                    "change": "modify",
                    "additions": 0,
                    "deletions": 0,
                    "binary": true,
                    "patch": patch,
                })),
            );
            continue;
        }
        let Some(ref tmp) = tmp_dir else {
            listing_incomplete = true;
            continue;
        };
        let old_tmp = tmp.0.join(format!("old-{}", new_uuid()));
        let new_tmp = tmp.0.join(format!("new-{}", new_uuid()));
        if tokio::fs::write(&old_tmp, &old_bytes).await.is_err()
            || tokio::fs::write(&new_tmp, &new_bytes).await.is_err()
        {
            let _ = tokio::fs::remove_file(&old_tmp).await;
            let _ = tokio::fs::remove_file(&new_tmp).await;
            listing_incomplete = true;
            continue;
        }
        let old_s = old_tmp.to_string_lossy().into_owned();
        let new_s = new_tmp.to_string_lossy().into_owned();
        let diff_res = if can_build_patch {
            boundary
                .run_no_index(&[
                    "-c",
                    "core.quotepath=false",
                    "diff",
                    "--no-index",
                    "--patch",
                    "--no-color",
                    "--",
                    &old_s,
                    &new_s,
                ])
                .await
        } else {
            boundary
                .run_no_index(&[
                    "-c",
                    "core.quotepath=false",
                    "diff",
                    "--no-index",
                    "--numstat",
                    "-z",
                    "--no-color",
                    "--",
                    &old_s,
                    &new_s,
                ])
                .await
        };
        let _ = tokio::fs::remove_file(&old_tmp).await;
        let _ = tokio::fs::remove_file(&new_tmp).await;
        let diff_out = match diff_res {
            Ok(out) => out,
            Err(err @ PinnedGitError::Changed(_)) => return Err(err),
            Err(PinnedGitError::CommandFailed(_)) => {
                listing_incomplete = true;
                continue;
            }
        };
        if diff_out.status.success() {
            updates.insert(repo_rel, None);
            continue;
        }
        if diff_out.status.code() != Some(1) {
            listing_incomplete = true;
            continue;
        }
        if can_build_patch {
            *patch_budget_used += 1;
            let raw_patch = String::from_utf8_lossy(&diff_out.stdout).into_owned();
            let (patch, additions, deletions, binary) =
                rewrite_no_index_patch(&repo_rel, &raw_patch);
            updates.insert(
                repo_rel.clone(),
                Some(json!({
                    "path": repo_rel,
                    "change": "modify",
                    "additions": additions,
                    "deletions": deletions,
                    "binary": binary,
                    "patch": patch,
                })),
            );
        } else {
            if is_policy_lang {
                truncated = true;
            }
            if let Some((additions, deletions, binary)) = parse_no_index_numstat(&diff_out.stdout) {
                updates.insert(
                    repo_rel.clone(),
                    Some(json!({
                        "path": repo_rel,
                        "change": "modify",
                        "additions": additions,
                        "deletions": deletions,
                        "binary": binary,
                        "patch": "",
                    })),
                );
            } else {
                listing_incomplete = true;
            }
        }
    }
    apply_compare_updates(diff_text, files, &updates);
    Ok((truncated, listing_incomplete))
}

fn apply_compare_updates(
    diff_text: &mut String,
    files: &mut Vec<Value>,
    updates: &std::collections::HashMap<String, Option<Value>>,
) {
    if updates.is_empty() {
        return;
    }
    let sections = split_unified_diff_by_file(diff_text);
    let mut rebuilt = String::new();
    for (path, section, _) in sections {
        let piece = match updates.get(&path) {
            Some(None) => continue,
            Some(Some(val)) => val.get("patch").and_then(Value::as_str).unwrap_or(&section),
            None => section.as_str(),
        };
        if piece.is_empty() {
            continue;
        }
        if !rebuilt.is_empty() && !rebuilt.ends_with('\n') {
            rebuilt.push('\n');
        }
        rebuilt.push_str(piece);
    }
    *diff_text = rebuilt;
    let mut new_files = Vec::with_capacity(files.len());
    for entry in files.drain(..) {
        let path = entry.get("path").and_then(Value::as_str);
        match path.and_then(|p| updates.get(p)) {
            Some(None) => {}
            Some(Some(val)) => new_files.push(val.clone()),
            None => new_files.push(entry),
        }
    }
    *files = new_files;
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
    let changes_repository = *method == Method::POST && matches!(sub, "git/commit" | "git/push");
    let reads_diff = *method == Method::POST && sub == "diff";
    let compare_target = if let Some(Ok(body)) = &diff_body
        && body.get("kind").and_then(Value::as_str) == Some("compare")
    {
        match resolve_compare_target_session(ctx, body).await {
            Ok(found) => Some(found),
            Err(resp) => return Some(*resp),
        }
    } else {
        None
    };
    if changes_repository
        && let Some(refusal) = crate::features::af_cli::access::refuse_phone_outside_project(
            session.project_id.as_deref().unwrap_or_default(),
            &ctx.as_batch2().as_af(),
        )
        .await
    {
        return Some(refusal);
    }
    let session_id = session.id.clone();
    if let Err(err) = run_db(ctx.db, move |db| {
        db.ensure_session_worktree_available(&session_id)
    })
    .await
    {
        return Some(db_error_response(err, &b1));
    }
    let raw_workdir =
        match crate::session_runner::resolve_effective_session_cwd(ctx.db, ctx.data_dir, &session)
            .await
        {
            Ok(dir) => PathBuf::from(dir),
            Err((code, msg)) => return Some(ctx.err(StatusCode::NOT_FOUND, code, &msg)),
        };

    let (canonical_workdir, verified_workdir_handle) = if raw_workdir.is_dir() {
        let raw_owned = raw_workdir.clone();
        match tokio::task::spawn_blocking(move || {
            let canon = fs::canonicalize(&raw_owned).ok()?;
            if !canon.is_dir() {
                return None;
            }
            let (handle, resolved) =
                af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&canon).ok()?;
            Some((resolved, handle))
        })
        .await
        {
            Ok(Some((resolved, handle))) => (Some(resolved), Some(handle)),
            _ => (None, None),
        }
    } else {
        (None, None)
    };
    let (Some(workdir), Some(workdir_handle)) = (canonical_workdir, verified_workdir_handle) else {
        return Some(ctx.err(
            StatusCode::NOT_FOUND,
            "workdir_not_found",
            "Session working directory does not exist",
        ));
    };
    if (changes_repository || reads_diff)
        && let Some(refusal) = refuse_phone_outside_folder(
            ctx,
            session.project_id.as_deref().unwrap_or_default(),
            &workdir,
        )
        .await
    {
        return Some(refusal);
    }
    let git_boundary =
        match PinnedGitBoundary::open_and_verify(workdir.clone(), workdir_handle).await {
            Ok(b) => b,
            Err(PinnedGitInitError::NotARepo) => {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "not_a_repo",
                    "Session working directory is not a git repository",
                ));
            }
            Err(PinnedGitInitError::Changed(msg)) => {
                return Some(ctx.err(StatusCode::FORBIDDEN, "project_forbidden", &msg));
            }
        };

    match (method, sub) {
        (&Method::GET, "git/status") => {
            let (raw_bytes, stdout_truncated) =
                match run_git_status_porcelain_z(&git_boundary).await {
                    Ok(res) => res,
                    Err(PinnedGitError::Changed(msg)) => {
                        return Some(ctx.err(StatusCode::FORBIDDEN, "project_forbidden", &msg));
                    }
                    Err(PinnedGitError::CommandFailed(msg)) => {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "git_status_failed",
                            &msg,
                        ));
                    }
                };
            let (branch, ahead, behind, mut files, entries_truncated) =
                parse_git_status_output_z(&raw_bytes, MAX_GIT_STATUS_FILES);
            let resolver =
                build_file_read_path_resolver(ctx, &session, Some(git_boundary.toplevel.clone()))
                    .await;
            annotate_verified_read_paths(&resolver, &mut files, false).await;
            let truncated = stdout_truncated || entries_truncated;
            Some(json_response_opts(
                StatusCode::OK,
                &json!({
                    "clean": files.is_empty() && !truncated,
                    "branch": branch,
                    "baseBranch": session.base_branch,
                    "ahead": ahead,
                    "behind": behind,
                    "files": files,
                    "truncated": truncated,
                    "pathEncoding": "raw"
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
            let (target_ref, include_untracked, compare_against) = if let Some((
                other,
                checkpoints,
            )) = compare_target
            {
                match resolve_compare_target_commit(
                    ctx,
                    &session,
                    &git_boundary,
                    &other,
                    &checkpoints,
                )
                .await
                {
                    Ok((commit_sha, against)) => (Some(commit_sha), true, Some(against)),
                    Err(resp) => return Some(*resp),
                }
            } else {
                let from_ref = body
                    .get("fromRef")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if let Some(ref r) = from_ref {
                    if !is_safe_git_ref(r) {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_git_ref",
                            "Invalid git reference",
                        ));
                    }
                    match is_allowed_scoped_from_ref(ctx, &session.id, r).await {
                        Ok(true) => {}
                        Ok(false) => {
                            return Some(ctx.err(
                                StatusCode::FORBIDDEN,
                                "forbidden",
                                "Project-scoped mobile sessions may only diff against HEAD or this session's own checkpoints.",
                            ));
                        }
                        Err(resp) => return Some(*resp),
                    }
                }
                let has_head = match git_boundary
                    .run_readonly(&["rev-parse", "--verify", "HEAD"])
                    .await
                {
                    Ok(o) => o.status.success(),
                    Err(err @ PinnedGitError::Changed(_)) => {
                        return Some(err.into_diff_response(ctx));
                    }
                    Err(PinnedGitError::CommandFailed(_)) => false,
                };
                let include_untracked = from_ref.is_none();
                let target_ref = from_ref.or_else(|| has_head.then(|| "HEAD".to_string()));
                (target_ref, include_untracked, None)
            };
            let is_scoped_mobile = if crate::http_primitives::is_valid_mobile_scope(ctx.actor) {
                match ctx.as_batch1().recall_scope {
                    Ok(RecallProjectScope::Unrestricted) => false,
                    Ok(_) => true,
                    Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
                }
            } else {
                false
            };
            let repo_prefix = git_boundary.repo_prefix.clone();
            let scope_to_workdir = is_scoped_mobile && !repo_prefix.is_empty();
            if is_scoped_mobile
                && let Some(refusal) = refuse_scoped_diff_monorepo_escape(
                    ctx,
                    session.project_id.as_deref().unwrap_or_default(),
                    &git_boundary.workdir,
                    &repo_prefix,
                )
                .await
            {
                return Some(refusal);
            }
            let sid_for_diff = session.id.clone();
            let pid_for_diff = session.project_id.clone();
            let (
                no_comment_policy,
                turns,
                risk_project,
                latest_chain,
                latest_non_check_turn_id,
                risk_lookup_error,
            ) = match run_db(ctx.db, move |db| {
                let mut lookup_error = false;
                let project = match pid_for_diff.as_deref() {
                    Some(pid) => match db.get_project(pid) {
                        Ok(p) => Some(p),
                        Err(_) => {
                            lookup_error = true;
                            None
                        }
                    },
                    None => None,
                };
                let policy_on = project.as_ref().is_some_and(|p| p.no_comment_policy);
                let turns = load_diff_turns(db, &sid_for_diff).unwrap_or_default();
                let latest_chain =
                    match db.get_latest_completion_check_chain_for_session(&sid_for_diff, None) {
                        Ok(chain) => chain,
                        Err(_) => {
                            lookup_error = true;
                            None
                        }
                    };
                let excluded = latest_chain
                    .as_ref()
                    .map(|c| c.auto_turn_ids())
                    .unwrap_or_default();
                let latest_non_check_turn_id = match db.list_turns(&sid_for_diff) {
                    Ok(all) => crate::diff_risk_briefing::latest_non_check_turn_id(&all, &excluded),
                    Err(_) => {
                        lookup_error = true;
                        None
                    }
                };
                Ok((
                    policy_on,
                    turns,
                    project,
                    latest_chain,
                    latest_non_check_turn_id,
                    lookup_error,
                ))
            })
            .await
            {
                Ok(tuple) => tuple,
                Err(_) => (false, Vec::new(), None, None, None, true),
            };
            let pre_diff_code_fingerprint = if latest_chain.is_some() {
                crate::completion_checks::compute_code_fingerprint(&git_boundary.workdir)
                    .await
                    .ok()
            } else {
                None
            };
            let mut diff_args = vec![
                "-c",
                "core.quotepath=false",
                "-c",
                "diff.noprefix=false",
                "-c",
                "diff.mnemonicPrefix=false",
                "diff",
                "--no-relative",
                "--patch",
                "--no-color",
            ];
            if let Some(r) = target_ref.as_deref() {
                diff_args.push(r);
            }
            if scope_to_workdir {
                diff_args.push("--");
                diff_args.push(".");
            }
            let (mut diff_text, diff_truncated) = if compare_against.is_some() {
                match git_boundary
                    .run_readonly_capped(&diff_args, &[], MAX_COMPARE_DIFF_BYTES)
                    .await
                {
                    Ok(o) if o.success => {
                        let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
                        if o.truncated {
                            truncate_to_line_boundary(&mut text);
                        }
                        (text, o.truncated)
                    }
                    Ok(o) => {
                        return Some(ctx.err(
                            StatusCode::CONFLICT,
                            "git_diff_failed",
                            &String::from_utf8_lossy(&o.stderr),
                        ));
                    }
                    Err(err) => return Some(err.into_diff_response(ctx)),
                }
            } else {
                match git_boundary.run_readonly(&diff_args).await {
                    Ok(o) if o.status.success() => {
                        (String::from_utf8_lossy(&o.stdout).into_owned(), false)
                    }
                    Ok(o) => {
                        return Some(ctx.err(
                            StatusCode::CONFLICT,
                            "git_diff_failed",
                            &String::from_utf8_lossy(&o.stderr),
                        ));
                    }
                    Err(err) => return Some(err.into_diff_response(ctx)),
                }
            };
            let mut stat_args = vec![
                "-c",
                "core.quotepath=false",
                "diff",
                "--no-relative",
                "--numstat",
                "-z",
            ];
            if let Some(r) = target_ref.as_deref() {
                stat_args.push(r);
            }
            if scope_to_workdir {
                stat_args.push("--");
                stat_args.push(".");
            }
            let (mut files, stat_truncated, stat_incomplete) = if compare_against.is_some() {
                match git_boundary
                    .run_readonly_capped(&stat_args, &[], MAX_COMPARE_NUMSTAT_BYTES)
                    .await
                {
                    Ok(o) if o.success => {
                        let mut stat_bytes = o.stdout;
                        if o.truncated {
                            if let Some(pos) = stat_bytes.iter().rposition(|b| *b == 0) {
                                stat_bytes.truncate(pos + 1);
                            } else {
                                stat_bytes.clear();
                            }
                        }
                        let (parsed, bad) = parse_numstat_files_z_checked(&stat_bytes, &diff_text);
                        (parsed, o.truncated, bad)
                    }
                    Ok(_) | Err(PinnedGitError::CommandFailed(_)) => (Vec::new(), false, true),
                    Err(err @ PinnedGitError::Changed(_)) => {
                        return Some(err.into_diff_response(ctx));
                    }
                }
            } else {
                match git_boundary.run_readonly(&stat_args).await {
                    Ok(o) if o.status.success() => {
                        let (parsed, bad) = parse_numstat_files_z_checked(&o.stdout, &diff_text);
                        (parsed, false, bad)
                    }
                    Ok(_) | Err(PinnedGitError::CommandFailed(_)) => (Vec::new(), false, true),
                    Err(err @ PinnedGitError::Changed(_)) => {
                        return Some(err.into_diff_response(ctx));
                    }
                }
            };
            let compare_truncated = diff_truncated || stat_truncated;
            let mut untracked_patch_count = 0usize;
            let use_toplevel = !scope_to_workdir && !repo_prefix.is_empty();
            let (untracked_truncated, untracked_any_truncated, untracked_incomplete) =
                if include_untracked {
                    let (append_truncated, append_any_truncated, append_incomplete) =
                        match append_untracked_files_to_diff(
                            &git_boundary,
                            use_toplevel,
                            &mut diff_text,
                            &mut files,
                            no_comment_policy,
                            compare_against.is_some(),
                            &mut untracked_patch_count,
                        )
                        .await
                        {
                            Ok(triple) => triple,
                            Err(err) => return Some(err.into_diff_response(ctx)),
                        };
                    let (reconcile_truncated, reconcile_incomplete) = if compare_against.is_some()
                        && let Some(ref target) = target_ref
                    {
                        match reconcile_compare_untracked_files_checked(
                            CompareReconcileContext {
                                boundary: &git_boundary,
                                use_toplevel,
                                target_ref: target,
                                track_policy_truncation: no_comment_policy,
                            },
                            &mut diff_text,
                            &mut files,
                            &mut untracked_patch_count,
                        )
                        .await
                        {
                            Ok(pair) => pair,
                            Err(err) => return Some(err.into_diff_response(ctx)),
                        }
                    } else {
                        (false, false)
                    };
                    (
                        append_truncated || reconcile_truncated,
                        append_any_truncated || reconcile_truncated,
                        append_incomplete || reconcile_incomplete,
                    )
                } else {
                    (false, false, false)
                };
            let comment_policy = if no_comment_policy {
                crate::comment_policy::check_worktree_diff(
                    &git_boundary.workdir,
                    &diff_text,
                    untracked_truncated || compare_truncated,
                )
                .await
            } else {
                None
            };
            let post_diff_code_fingerprint = if latest_chain.is_some() {
                crate::completion_checks::compute_code_fingerprint(&git_boundary.workdir)
                    .await
                    .ok()
            } else {
                None
            };
            let current_code_fingerprint =
                match (pre_diff_code_fingerprint, post_diff_code_fingerprint) {
                    (Some(before), Some(after)) if before == after => Some(before),
                    _ => None,
                };
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let risk_briefing = crate::diff_risk_briefing::compute_risk_briefing_async(
                crate::diff_risk_briefing::RiskBriefingRequest {
                    project: risk_project,
                    data_dir: ctx.data_dir.to_path_buf(),
                    is_owner,
                    repo_root: Some(git_boundary.toplevel.clone()),
                    files: files.clone(),
                    diff_incomplete: compare_truncated
                        || untracked_any_truncated
                        || stat_incomplete
                        || untracked_incomplete,
                    latest_chain,
                    latest_non_check_turn_id,
                    target_turn_id: None,
                    current_code_fingerprint,
                    enforce_code_fingerprint: true,
                    lookup_error: risk_lookup_error,
                },
            )
            .await;
            if let Err(err) = git_boundary.verify().await {
                return Some(err.into_diff_response(ctx));
            }
            let resolver =
                build_file_read_path_resolver(ctx, &session, Some(git_boundary.toplevel.clone()))
                    .await;
            annotate_verified_read_paths(&resolver, &mut files, false).await;
            let scope_resp = if let Some(ref against) = compare_against {
                json!({ "kind": "compare", "sessionId": against["sessionId"] })
            } else if body.get("kind").and_then(Value::as_str).is_some() {
                body
            } else {
                json!({ "kind": "uncommitted" })
            };
            let mut payload = json!({
                "scope": scope_resp,
                "diff": diff_text,
                "files": files,
                "turns": turns,
            });
            if let Some(against) = compare_against {
                payload["against"] = against;
                payload["truncated"] = json!(compare_truncated || untracked_any_truncated);
            }
            if let Some(report) = comment_policy
                && let Ok(val) = serde_json::to_value(&report)
            {
                payload["commentPolicy"] = val;
            }
            if let Some(briefing) = risk_briefing
                && let Ok(val) = serde_json::to_value(&briefing)
            {
                payload["riskBriefing"] = val;
            }
            Some(json_response_opts(
                StatusCode::OK,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        (&Method::POST, "git/commit") => Some(
            workbench_git_commit(
                ctx,
                &session.id,
                session.project_id.as_deref(),
                session.branch.as_deref(),
                &workdir,
            )
            .await,
        ),
        (&Method::POST, "git/push") => Some(
            workbench_git_push(ctx, &session.id, session.project_id.as_deref(), &workdir).await,
        ),
        _ => None,
    }
}

struct AbortOnDrop<T>(Option<tokio::task::JoinHandle<T>>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

pub(crate) enum WorkspaceLease {
    Wait,
    Held(crate::workspace_isolation::WorkspaceWriteLease),
    Skip,
}

pub(crate) async fn run_with_workspace_write_lease<T, F, Fut>(
    ctx: &Batch3Context<'_>,
    workdir: &Path,
    err_code: &'static str,
    action: F,
) -> Result<T, Box<Response<Full<Bytes>>>>
where
    T: Send + 'static,
    F: FnOnce(PathBuf) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    run_with_optional_workspace_lease(ctx, workdir, err_code, WorkspaceLease::Wait, action).await
}

pub(crate) async fn run_with_optional_workspace_lease<T, F, Fut>(
    ctx: &Batch3Context<'_>,
    workdir: &Path,
    err_code: &'static str,
    lease: WorkspaceLease,
    action: F,
) -> Result<T, Box<Response<Full<Bytes>>>>
where
    T: Send + 'static,
    F: FnOnce(PathBuf) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    let shutdown_rx = ctx.state.subscribe_shutdown();
    if shutdown_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Err(Box::new(ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            "shutting_down",
            "Nara server is shutting down",
        )));
    }
    let lease = match lease {
        WorkspaceLease::Wait => {
            Some(wait_for_workspace_write_lease(ctx, workdir, shutdown_rx).await?)
        }
        WorkspaceLease::Held(lease) => Some(lease),
        WorkspaceLease::Skip => None,
    };
    let owned_workdir = workdir.to_path_buf();
    let workdir_str = owned_workdir.to_string_lossy().into_owned();
    if let Err(err) = af_desk_db::worktree_claims::ensure_paths_not_retiring(&[&workdir_str]) {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "worktree_retiring",
            &err.to_string(),
        )));
    }
    let join_handle = tokio::spawn(async move {
        let _lease = lease;
        action(owned_workdir).await
    });
    join_handle.await.map_err(|err| {
        Box::new(ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            err_code,
            &format!("Git task failed: {err}"),
        ))
    })
}

async fn wait_for_workspace_write_lease(
    ctx: &Batch3Context<'_>,
    workdir: &Path,
    shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<crate::workspace_isolation::WorkspaceWriteLease, Box<Response<Full<Bytes>>>> {
    let (mut cancel_rx, _bridge_guard) = match shutdown_rx {
        Some(mut rx) => {
            let (tx, rx_oneshot) = tokio::sync::oneshot::channel::<()>();
            let handle = tokio::spawn(async move {
                let _ = rx.wait_for(|stopping| *stopping).await;
                let _ = tx.send(());
            });
            (Some(rx_oneshot), AbortOnDrop(Some(handle)))
        }
        None => (None, AbortOnDrop(None)),
    };
    let timeout = ctx.state.workspace_write_lease_timeout();
    let lease = match crate::workspace_isolation::acquire_workspace_write_lease_for_request(
        workdir,
        cancel_rx.as_mut(),
        timeout,
    )
    .await
    {
        crate::workspace_isolation::LeaseAcquireOutcome::Acquired(lease) => lease,
        crate::workspace_isolation::LeaseAcquireOutcome::Cancelled => {
            return Err(Box::new(ctx.err(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "Nara server is shutting down",
            )));
        }
        crate::workspace_isolation::LeaseAcquireOutcome::TimedOut => {
            return Err(Box::new(ctx.err(
                StatusCode::CONFLICT,
                "workspace_lease_timeout",
                "작업 폴더 사용 대기 시간이 초과되었습니다.",
            )));
        }
    };
    drop(_bridge_guard);
    Ok(lease)
}

async fn workbench_git_commit(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    project_id: Option<&str>,
    session_branch: Option<&str>,
    workdir: &Path,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(message) = body
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Commit message is required",
        );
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
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Invalid repository path",
            );
        }
    }
    let stage_all = body.get("stageAll").and_then(Value::as_bool) != Some(false);

    let db = std::sync::Arc::clone(ctx.db);
    let sid_lease = session_id.to_string();
    let fallback_branch = session_branch.map(ToString::to_string);
    let outcome = run_with_workspace_write_lease(
        ctx,
        workdir,
        "git_commit_failed",
        move |workdir| async move {
            let sid_check = sid_lease.clone();
            if let Err(err) = run_db(&db, move |d| {
                d.ensure_session_worktree_available(&sid_check)
            })
            .await
            {
                return Err((StatusCode::CONFLICT, "worktree_retiring", err.to_string()));
            }
            let (repo_root, workdir_prefix) = resolve_repo_root_and_prefix(&workdir).await?;
            let mut repo_paths = Vec::with_capacity(paths.len());
            for p in &paths {
                let Some(norm) = join_repo_rel_path(&workdir_prefix, p) else {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "invalid_path",
                        "Invalid repository path".to_string(),
                    ));
                };
                repo_paths.push(norm);
            }
            let safe_untracked_repo_rel: Vec<String> = if repo_paths.is_empty() && stage_all {
                let untracked_out = match run_git_readonly(
                    &workdir,
                    &["ls-files", "--others", "--exclude-standard", "-z"],
                )
                .await
                {
                    Ok(o) if o.status.success() => o.stdout,
                    Ok(o) => return Err(git_commit_output_error(&o)),
                    Err(msg) => {
                        return Err((StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg));
                    }
                };
                parse_nul_utf8_paths(&untracked_out)
                    .into_iter()
                    .filter_map(|p| join_repo_rel_path(&workdir_prefix, &p))
                    .filter(|p| !is_sensitive_untracked_git_status_path(p))
                    .collect()
            } else {
                Vec::new()
            };
            ensure_no_unresolved_conflicts(
                &repo_root,
                &repo_paths,
                stage_all,
                &safe_untracked_repo_rel,
            )
            .await?;
            if !repo_paths.is_empty() {
                let mut add_args: Vec<&str> = Vec::with_capacity(repo_paths.len() + 3);
                add_args.push("--literal-pathspecs");
                add_args.push("add");
                add_args.push("--");
                for p in &repo_paths {
                    add_args.push(p.as_str());
                }
                match run_git(&repo_root, &add_args).await {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => return Err(git_commit_output_error(&o)),
                    Err(msg) => {
                        return Err((StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg));
                    }
                }
            } else if stage_all {
                match run_git(&repo_root, &["add", "-u"]).await {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => return Err(git_commit_output_error(&o)),
                    Err(msg) => {
                        return Err((StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg));
                    }
                }
                for chunk in safe_untracked_repo_rel.chunks(100) {
                    let mut add_args: Vec<&str> = Vec::with_capacity(chunk.len() + 3);
                    add_args.push("--literal-pathspecs");
                    add_args.push("add");
                    add_args.push("--");
                    for p in chunk {
                        add_args.push(p.as_str());
                    }
                    match run_git(&repo_root, &add_args).await {
                        Ok(o) if o.status.success() => {}
                        Ok(o) => return Err(git_commit_output_error(&o)),
                        Err(msg) => {
                            return Err((
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "git_commit_failed",
                                msg,
                            ));
                        }
                    }
                }
            }
            match run_git_with_timeout(
                &repo_root,
                &["commit", "-m", &message],
                false,
                GIT_COMMIT_TIMEOUT,
            )
            .await
            {
                Ok(o) if o.status.success() => {}
                Ok(o) => return Err(git_commit_output_error(&o)),
                Err(msg) => {
                    return Err((StatusCode::INTERNAL_SERVER_ERROR, "git_commit_failed", msg));
                }
            }
            let sha = run_git(&repo_root, &["rev-parse", "HEAD"])
                .await
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let ev_branch = current_branch(&workdir).await.ok().or(fallback_branch);
            let ev_sha = (!sha.is_empty()).then(|| sha.clone());
            Ok((
                json!({ "ok": true, "sha": sha, "commitSha": sha, "message": message }),
                ev_branch,
                ev_sha,
            ))
        },
    )
    .await;

    match outcome {
        Ok(Ok((payload, ev_branch, ev_sha))) => {
            emit_git_updated(ctx, session_id, project_id, "commit", ev_branch, ev_sha).await;
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Ok(Err((status, code, detail))) => ctx.err(status, code, &detail),
        Err(resp) => *resp,
    }
}

type GitRefusal = (StatusCode, &'static str, String);

fn git_push_failed(detail: String) -> GitRefusal {
    (StatusCode::INTERNAL_SERVER_ERROR, "git_push_failed", detail)
}

async fn require_registered_remote(workdir: &Path, remote: &str) -> Result<(), GitRefusal> {
    let listed = run_git_readonly(workdir, &["remote", "-v"])
        .await
        .map_err(git_push_failed)?;
    if !listed.status.success() {
        return Err(git_push_failed(
            String::from_utf8_lossy(&listed.stderr).into_owned(),
        ));
    }
    let registered = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.strip_suffix(" (push)")?.split_once('\t'))
        .any(|(name, address)| name == remote || address == remote);
    if registered {
        return Ok(());
    }
    Err((
        StatusCode::BAD_REQUEST,
        "unregistered_remote",
        "Push only to a remote registered in this repository".to_string(),
    ))
}

async fn current_branch(workdir: &Path) -> Result<String, GitRefusal> {
    let head = run_git_readonly(workdir, &["symbolic-ref", "--quiet", "HEAD"])
        .await
        .map_err(git_push_failed)?;
    if !matches!(head.status.code(), Some(0 | 1)) {
        return Err(git_push_failed(
            String::from_utf8_lossy(&head.stderr).into_owned(),
        ));
    }
    String::from_utf8_lossy(&head.stdout)
        .trim()
        .strip_prefix("refs/heads/")
        .map(ToString::to_string)
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                "detached_head",
                "Check out a branch before pushing".to_string(),
            )
        })
}

async fn is_configured_git_remote(workdir: &Path, remote: &str) -> bool {
    let Ok(output) = run_git_readonly(workdir, &["remote"]).await else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|name| name == remote)
}

fn sanitize_diagnostic_error(raw: &str) -> String {
    af_redact::redact_sensitive_text(raw)
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

async fn emit_git_updated(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    project_id: Option<&str>,
    action: &'static str,
    branch: Option<String>,
    commit_sha: Option<String>,
) {
    let ev_sid = session_id.to_string();
    let ev_payload = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "action": action,
        "branch": branch,
        "commitSha": commit_sha,
    });
    match run_db(ctx.db, move |d| {
        d.append_event(Some(&ev_sid), "git.updated", &ev_payload)
    })
    .await
    {
        Ok(_) => {
            crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        Err(err) => {
            let summary = sanitize_diagnostic_error(&err.to_string());
            let sid = sanitize_diagnostic_error(session_id);
            eprintln!("Failed to append git.updated ({action}) event for session {sid}: {summary}");
        }
    }
}

fn resolve_push_source_ref(branch: Option<&str>) -> Option<&str> {
    let Some(raw) = branch else {
        return Some("HEAD");
    };
    let stripped = raw.strip_prefix('+').unwrap_or(raw);
    if stripped.is_empty()
        || stripped.starts_with('-')
        || stripped.starts_with(':')
        || stripped.contains('*')
    {
        return None;
    }
    if let Some((src, dst)) = stripped.split_once(':') {
        if src.is_empty() || src.starts_with('-') || dst.is_empty() || dst.contains(':') {
            return None;
        }
        Some(src)
    } else {
        Some(stripped)
    }
}

fn should_set_push_upstream(branch: Option<&str>) -> bool {
    let Some(raw) = branch else {
        return true;
    };
    let stripped = raw.strip_prefix('+').unwrap_or(raw);
    if stripped.is_empty() || stripped.starts_with(':') || stripped.contains('*') {
        return false;
    }
    if let Some((src, dst)) = stripped.split_once(':') {
        !src.is_empty() && !dst.is_empty() && !dst.contains(':')
    } else {
        true
    }
}

fn normalize_push_refspec(raw: &str) -> (String, String) {
    if !raw.contains(':')
        && !raw.starts_with('+')
        && !raw.starts_with("refs/")
        && !raw.starts_with("heads/")
        && !raw.starts_with("tags/")
        && !raw.contains('*')
        && !matches!(raw, "HEAD" | "@")
    {
        let full_ref = format!("refs/heads/{raw}");
        (format!("{full_ref}:{full_ref}"), full_ref)
    } else {
        (raw.to_string(), raw.to_string())
    }
}

async fn workbench_git_push(
    ctx: &Batch3Context<'_>,
    session_id: &str,
    project_id: Option<&str>,
    workdir: &Path,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let remote = body
        .get("remote")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("origin")
        .to_string();
    if !is_safe_git_ref(&remote) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_git_ref",
            "Invalid remote name",
        );
    }
    let mut branch = body
        .get("branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref b) = branch
        && !is_safe_git_ref(b)
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_git_ref",
            "Invalid branch name",
        );
    }
    let force_with_lease = body
        .get("forceWithLease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut args = vec!["push".to_string()];
    if force_with_lease {
        args.push("--force-with-lease".to_string());
    }
    let upstream_candidate = should_set_push_upstream(branch.as_deref());
    args.push(remote.clone());
    let initial_push_source = branch.as_deref().filter(|raw| *raw != "HEAD").map(|raw| {
        let (refspec, source_ref) = normalize_push_refspec(raw);
        args.push(refspec);
        source_ref
    });

    let db = std::sync::Arc::clone(ctx.db);
    let sid_lease = session_id.to_string();
    let from_phone = ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD;
    let outcome = run_with_workspace_write_lease(
        ctx,
        workdir,
        "git_push_failed",
        move |workdir| async move {
            let sid_check = sid_lease.clone();
            if let Err(err) = run_db(&db, move |d| {
                d.ensure_session_worktree_available(&sid_check)
            })
            .await
            {
                return Err((StatusCode::CONFLICT, "worktree_retiring", err.to_string()));
            }
            let mut push_source_ref = initial_push_source;
            if from_phone {
                require_registered_remote(&workdir, &remote).await?;
            }
            if push_source_ref.is_none() {
                let current = current_branch(&workdir).await?;
                let full_ref = format!("refs/heads/{current}");
                args.push(format!("{full_ref}:{full_ref}"));
                push_source_ref = Some(full_ref);
                branch = Some(current);
            }
            if upstream_candidate && is_configured_git_remote(&workdir, &remote).await {
                let insert_at = if force_with_lease { 2 } else { 1 };
                args.insert(insert_at, "-u".to_string());
            }
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            match run_git_with_timeout(&workdir, &arg_refs, false, GIT_PUSH_TIMEOUT).await {
                Ok(o) if o.status.success() => {
                    let ev_branch = branch.clone();
                    let ev_sha = match resolve_push_source_ref(push_source_ref.as_deref()) {
                        Some(src_ref) => {
                            let rev_arg = format!("{src_ref}^{{commit}}");
                            run_git_readonly(&workdir, &["rev-parse", "--verify", &rev_arg])
                                .await
                                .ok()
                                .filter(|o| o.status.success())
                                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                                .filter(|s| !s.is_empty())
                        }
                        None => None,
                    };
                    Ok((
                        json!({ "ok": true, "remote": remote, "branch": branch }),
                        ev_branch,
                        ev_sha,
                    ))
                }
                Ok(o) => Err((
                    StatusCode::BAD_GATEWAY,
                    "git_push_failed",
                    String::from_utf8_lossy(&o.stderr).into_owned(),
                )),
                Err(msg) => Err((StatusCode::INTERNAL_SERVER_ERROR, "git_push_failed", msg)),
            }
        },
    )
    .await;

    match outcome {
        Ok(Ok((payload, ev_branch, ev_sha))) => {
            emit_git_updated(ctx, session_id, project_id, "push", ev_branch, ev_sha).await;
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Ok(Err((status, code, detail))) => ctx.err(status, code, &detail),
        Err(resp) => *resp,
    }
}

const MAX_QA_ARTIFACT_BYTES: u64 = 32 * 1024 * 1024;

fn is_allowed_qa_evidence_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:") || actor.starts_with("ssh_attach:")
}

fn resolve_strict_qa_artifact_path(
    root: &Path,
    rel: &str,
) -> Result<PathBuf, (&'static str, String)> {
    if rel.is_empty()
        || rel.contains('\0')
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || Path::new(rel).is_absolute()
    {
        return Err(("invalid_path", "Artifact path must be relative".to_string()));
    }
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "artifact_unverified",
            "QA artifact root does not exist".to_string(),
        )
    })?;
    let mut current = canon_root.clone();
    let mut normal_count = 0usize;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => {
                normal_count += 1;
                current.push(seg);
                let meta = fs::symlink_metadata(&current).map_err(|_| {
                    (
                        "artifact_unverified",
                        "Artifact file not found on disk".to_string(),
                    )
                })?;
                if meta.file_type().is_symlink() {
                    return Err((
                        "invalid_path",
                        "Artifact path must not traverse symlinks".to_string(),
                    ));
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(("invalid_path", "Path escapes root directory".to_string()));
            }
        }
    }
    if normal_count == 0 {
        return Err((
            "invalid_path",
            "Artifact path must not be empty".to_string(),
        ));
    }
    let final_meta = fs::symlink_metadata(&current).map_err(|_| {
        (
            "artifact_unverified",
            "Artifact file not found on disk".to_string(),
        )
    })?;
    if final_meta.file_type().is_symlink() {
        return Err((
            "invalid_path",
            "Artifact path must not be a symlink".to_string(),
        ));
    }
    if !final_meta.is_file() {
        return Err((
            "artifact_unverified",
            "Artifact path is not a regular file".to_string(),
        ));
    }
    let canon_target = fs::canonicalize(&current).map_err(|_| {
        (
            "artifact_unverified",
            "Artifact file could not be resolved".to_string(),
        )
    })?;
    if !canon_target.starts_with(&canon_root) {
        return Err(("invalid_path", "Path escapes root directory".to_string()));
    }
    Ok(canon_target)
}

fn read_strict_qa_artifact_bytes(
    root: &Path,
    rel: &str,
    max_bytes: u64,
    not_found_status: StatusCode,
    not_found_code: &'static str,
    oversize_status: StatusCode,
) -> Result<Vec<u8>, (StatusCode, &'static str, String)> {
    let target = resolve_strict_qa_artifact_path(root, rel).map_err(|(code, msg)| {
        if code == "invalid_path" {
            (StatusCode::BAD_REQUEST, "invalid_path", msg)
        } else {
            (not_found_status, not_found_code, msg)
        }
    })?;
    af_skill_bundle::fs_no_follow::read_opened_regular_no_follow(&target, max_bytes).map_err(
        |err| match err.code() {
            "symlink_rejected" | "symlink_not_allowed" => (
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Artifact path must not be a symlink".to_string(),
            ),
            "file_too_large" => (
                oversize_status,
                "artifact_unverified",
                "Artifact exceeds maximum allowed size".to_string(),
            ),
            _ => (
                not_found_status,
                not_found_code,
                "Failed to read artifact file on disk".to_string(),
            ),
        },
    )
}

fn verify_qa_artifacts_on_disk(
    root: &Path,
    artifacts: &[QaArtifactRef],
    max_bytes: u64,
) -> Result<(), (StatusCode, &'static str, String)> {
    for artifact in artifacts {
        let bytes = read_strict_qa_artifact_bytes(
            root,
            artifact.relative_path.as_str(),
            max_bytes,
            StatusCode::BAD_REQUEST,
            "artifact_unverified",
            StatusCode::BAD_REQUEST,
        )?;
        let actual_sha = sha256_lower_hex(&bytes);
        if artifact.sha256.as_str() != actual_sha {
            return Err((
                StatusCode::BAD_REQUEST,
                "artifact_unverified",
                "Artifact SHA-256 does not match file on disk".to_string(),
            ));
        }
        if artifact.size_bytes.get() != bytes.len() as u64 {
            return Err((
                StatusCode::BAD_REQUEST,
                "artifact_unverified",
                "Artifact sizeBytes does not match file on disk".to_string(),
            ));
        }
    }
    Ok(())
}

async fn fetch_qa_evidence(
    ctx: &Batch3Context<'_>,
    scope: RecallProjectScope,
    route_id: &str,
) -> Result<Value, DbError> {
    let requested = route_id.to_string();
    run_db(ctx.db, move |db| {
        let stored_id = if is_legacy_evidence_alias(&requested) {
            db.find_qa_evidence_id(|raw_id| legacy_evidence_alias(raw_id) == requested)?
        } else {
            None
        };
        let project_visible = scope.project_filter(db)?;
        db.get_qa_evidence(stored_id.as_deref().unwrap_or(&requested))?
            .filter(|record| record["projectId"].as_str().is_some_and(project_visible))
            .ok_or_else(|| DbError::NotFound {
                code: "evidence_not_found",
                message: format!("QA evidence not found: {requested}"),
            })
    })
    .await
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
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let project_filter = q.get("projectId").filter(|s| !s.is_empty()).cloned();
        let provider_filter = q.get("provider").filter(|s| !s.is_empty()).cloned();
        let res = run_db(ctx.db, move |db| {
            let mut runs = db.list_harness_progress(scope.allowed_in(db)?.as_deref())?;
            crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut runs)?;
            let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
            runs.retain(|run| {
                let project_id = run.get("projectId").and_then(Value::as_str);
                project_filter
                    .as_deref()
                    .is_none_or(|wanted| scope.allows_requested(Some(wanted), project_id, &aliases))
                    && provider_filter
                        .as_deref()
                        .is_none_or(|p| run.get("provider").and_then(Value::as_str) == Some(p))
            });
            Ok(runs)
        })
        .await;
        return Some(match res {
            Ok(filtered) => {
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
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let mut found = vec![db.get_harness_progress(&rid, scope.allowed_in(db)?.as_deref())?];
            crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut found)?;
            found.pop().ok_or_else(|| DbError::NotFound {
                code: "harness_progress_not_found",
                message: format!("Harness progress not found for run {rid}"),
            })
        })
        .await;
        return Some(match res {
            Ok(snapshot) => {
                json_response_opts(StatusCode::OK, &snapshot, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    let scope = match recall_scope_for_request(ctx) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };

    if path == "/qa-evidence" {
        if *method == Method::GET {
            let query = match parse_qa_evidence_list_query(ctx.raw_query) {
                Ok(parsed) => parsed,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", &msg));
                }
            };
            let pid = query.project_id.clone().map(SegmentId::into_string);
            let rid = query.run_id.clone().map(SegmentId::into_string);
            let lyr = query.layer.as_ref().map(wire_name);
            let res = run_db(ctx.db, move |db| {
                let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                db.list_qa_evidence(
                    pid.as_deref().filter(|_| !scope.is_restricted()),
                    rid.as_deref(),
                    lyr.as_deref(),
                    |project_id| {
                        !scope.is_restricted()
                            || scope.allows_requested(pid.as_deref(), Some(project_id), &aliases)
                    },
                )
            })
            .await;
            return Some(match res {
                Ok(items) => {
                    let payload = qa_evidence_list_response(&items, &query);
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            if !is_allowed_qa_evidence_actor(ctx.actor) {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Submitting QA evidence is not permitted for this actor.",
                ));
            }
            let raw_body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let parsed_req = match parse_qa_evidence_submission(raw_body) {
                Ok(v) => v,
                Err(err) => return Some(ctx.err(StatusCode::BAD_REQUEST, err.code, &err.message)),
            };
            let root = qa_evidence_artifact_root(ctx);
            let verified_req = tokio::task::spawn_blocking(move || {
                verify_qa_artifacts_on_disk(
                    &root,
                    parsed_req.artifacts.as_slice(),
                    MAX_QA_ARTIFACT_BYTES,
                )
                .map(|()| parsed_req)
            })
            .await;
            let parsed_req = match verified_req {
                Ok(Ok(v)) => v,
                Ok(Err((status, code, msg))) => return Some(ctx.err(status, code, &msg)),
                Err(_) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "Artifact verification task failed",
                    ));
                }
            };
            let submitted_by = ctx.actor.to_string();
            let record = match qa_evidence_record_from_submission(parsed_req, &submitted_by) {
                Ok(v) => v,
                Err(err) => return Some(ctx.err(StatusCode::BAD_REQUEST, err.code, &err.message)),
            };
            let res = run_db(ctx.db, move |db| {
                db.create_qa_evidence(&serde_json::to_value(&record)?, &submitted_by)
            })
            .await;
            return Some(match res {
                Ok(record) => {
                    let typed = read_stored_qa_evidence(&record, &QaEvidenceListQuery::default());
                    json_response_opts(StatusCode::CREATED, &typed, ctx.csp_host, ctx.skip_csp)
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
            let record = match fetch_qa_evidence(ctx, scope, evidence_id).await {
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
            let rel_owned = rel_path.to_string();
            let read_res = tokio::task::spawn_blocking(move || {
                let bytes = read_strict_qa_artifact_bytes(
                    &root,
                    &rel_owned,
                    MAX_QA_ARTIFACT_BYTES,
                    StatusCode::NOT_FOUND,
                    "image_not_found",
                    StatusCode::CONFLICT,
                )?;
                let actual_sha = sha256_lower_hex(&bytes);
                Ok::<(Vec<u8>, String), (StatusCode, &'static str, String)>((bytes, actual_sha))
            })
            .await;
            let (bytes, actual_sha) = match read_res {
                Ok(Ok(pair)) => pair,
                Ok(Err((status, code, msg))) => return Some(ctx.err(status, code, &msg)),
                Err(_) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        "Image read task failed",
                    ));
                }
            };
            let expected_sha = artifact
                .get("sha256")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if !expected_sha.is_some_and(|s| s.eq_ignore_ascii_case(&actual_sha)) {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "artifact_unverified",
                    "Image artifact SHA-256 missing or mismatch",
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
            return Some(match fetch_qa_evidence(ctx, scope, rest).await {
                Ok(record) => {
                    let typed = read_stored_qa_evidence(&record, &QaEvidenceListQuery::default());
                    json_response_opts(StatusCode::OK, &typed, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    None
}

#[cfg(test)]
mod sensitive_untracked_path_tests {
    use super::is_sensitive_untracked_git_status_path;
    use crate::providers::registered_descriptors;

    #[test]
    fn every_provider_settings_dir_is_hidden_and_lookalikes_stay_visible() {
        for descriptor in registered_descriptors() {
            for name in descriptor.credential_file_names() {
                assert!(is_sensitive_untracked_git_status_path(name), "{name}");
                assert!(!is_sensitive_untracked_git_status_path(&format!(
                    "src/{name}.md"
                )));
            }
            for dir in descriptor.settings_dirs() {
                for hidden in [
                    format!("{dir}/notes.md"),
                    format!("sub/{}/notes.md", dir.to_ascii_uppercase()),
                ] {
                    assert!(is_sensitive_untracked_git_status_path(&hidden), "{hidden}");
                }
                let visible = format!("src/{}/notes.md", dir.trim_start_matches('.'));
                assert!(
                    !is_sensitive_untracked_git_status_path(&visible),
                    "{visible}"
                );
            }
        }
    }
}

#[cfg(test)]
mod qa_evidence_security_tests {
    use super::{is_allowed_qa_evidence_actor, verify_qa_artifacts_on_disk};
    use crate::routes_batch3::qa_evidence_contract::{
        MAX_QA_ARTIFACTS_PER_RECORD, parse_qa_evidence_submission,
    };
    use af_desk_db::write::{new_uuid, sha256_lower_hex};
    use http::StatusCode;
    use serde_json::{Value, json};
    use std::fs;

    fn submit_with_artifacts(artifacts: Value) -> Value {
        json!({
            "projectId": "proj-sec",
            "layer": "release_build",
            "hostCli": "codex",
            "build": {
                "platform": "android",
                "packageName": "com.example.sec",
                "sourceCommitSha": "a".repeat(40),
                "artifactSha256": "b".repeat(64),
                "versionCode": 1,
                "versionName": "1.0.0",
                "buildVariant": "release",
                "producer": "ci"
            },
            "artifacts": artifacts
        })
    }

    fn png_artifact(path: &str, sha256: &str, size_bytes: u64) -> Value {
        json!({
            "artifactId": "shot-1",
            "kind": "moru_screenshot_jpeg",
            "relativePath": path,
            "mimeType": "image/png",
            "sha256": sha256,
            "sizeBytes": size_bytes,
            "capturedAt": "2026-12-22T04:30:00.000Z",
            "humanExportApproved": false
        })
    }

    #[test]
    fn qa_evidence_actor_allowlist_rejects_mobile_and_unknown_actors() {
        assert!(is_allowed_qa_evidence_actor("desktop_owner:local-human"));
        assert!(is_allowed_qa_evidence_actor("ssh_attach:sess-1"));
        assert!(!is_allowed_qa_evidence_actor("mobile:standard"));
        assert!(!is_allowed_qa_evidence_actor("mobile:readonly"));
        assert!(!is_allowed_qa_evidence_actor("qa:node"));
        assert!(!is_allowed_qa_evidence_actor("anonymous"));
        assert!(!is_allowed_qa_evidence_actor(""));
    }

    #[test]
    fn qa_artifact_verifier_enforces_size_limit_nul_dir_symlink_count_and_strict_sha() {
        let base = std::env::temp_dir().join(format!("af-qa-sec-{}", new_uuid()));
        let root = base.join("qa-evidence");
        let shots = root.join("shots");
        fs::create_dir_all(&shots).expect("mkdir shots");
        let payload = b"0123456789abcdef";
        fs::write(shots.join("ok.png"), payload).expect("write ok");
        let lower_sha = sha256_lower_hex(payload);
        let upper_sha = format!("  {}  ", lower_sha.to_ascii_uppercase());

        let upper_err = parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
            "shots/ok.png",
            &upper_sha,
            payload.len() as u64
        )])))
        .expect_err("uppercase padded sha rejected");
        assert_eq!(upper_err.code, "artifact_unverified");

        let valid_req = parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
            "shots/ok.png",
            &lower_sha,
            payload.len() as u64
        )])))
        .expect("valid lowercase sha");
        let valid_artifacts = valid_req.artifacts;
        verify_qa_artifacts_on_disk(&root, valid_artifacts.as_slice(), 64).expect("fits in limit");

        let err = verify_qa_artifacts_on_disk(&root, valid_artifacts.as_slice(), 8)
            .expect_err("oversize rejected");
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
        assert_eq!(err.1, "artifact_unverified");

        let nul_err = parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
            "shots\u{0000}ok.png",
            &lower_sha,
            payload.len() as u64
        )])))
        .expect_err("nul rejected");
        assert_eq!(nul_err.code, "invalid_path");

        for unsafe_path in [
            "shots/CON.png",
            "shots/PROGRA~1.png",
            ".agent-flow/ok.png",
            "shots/./ok.png",
        ] {
            let err = parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
                unsafe_path,
                &lower_sha,
                payload.len() as u64
            )])))
            .expect_err("unsafe path rejected");
            assert_eq!(err.code, "invalid_path", "{unsafe_path}");
        }

        #[cfg(unix)]
        {
            let outside_dir = base.join("outside-dir");
            fs::create_dir_all(&outside_dir).expect("mkdir outside");
            fs::write(outside_dir.join("leak.png"), payload).expect("write leak");
            std::os::unix::fs::symlink(&outside_dir, root.join("linked-dir")).expect("symlink dir");
            let dir_sym_req =
                parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
                    "linked-dir/leak.png",
                    &lower_sha,
                    payload.len() as u64
                )])))
                .expect("syntactically valid path");
            let err = verify_qa_artifacts_on_disk(&root, dir_sym_req.artifacts.as_slice(), 64)
                .expect_err("intermediate dir symlink rejected");
            assert_eq!(err.0, StatusCode::BAD_REQUEST);
            assert_eq!(err.1, "invalid_path");

            std::os::unix::fs::symlink(&shots, root.join("in-root-alias"))
                .expect("in-root symlink dir");
            let in_root_req =
                parse_qa_evidence_submission(submit_with_artifacts(json!([png_artifact(
                    "in-root-alias/ok.png",
                    &lower_sha,
                    payload.len() as u64
                )])))
                .expect("syntactically valid path");
            let err = verify_qa_artifacts_on_disk(&root, in_root_req.artifacts.as_slice(), 64)
                .expect_err("in-root intermediate dir symlink rejected");
            assert_eq!(err.0, StatusCode::BAD_REQUEST);
            assert_eq!(err.1, "invalid_path");
        }

        let many: Vec<_> = (0..=MAX_QA_ARTIFACTS_PER_RECORD)
            .map(|_| png_artifact("shots/ok.png", &lower_sha, payload.len() as u64))
            .collect();
        let err = parse_qa_evidence_submission(submit_with_artifacts(Value::Array(many)))
            .expect_err("too many artifacts rejected");
        assert_eq!(err.code, "invalid_request");

        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod workbench_subpath_tests {
    use std::fs;
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use af_desk_db::write::new_uuid;
    use http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::Value;

    use crate::auth::IngressMode;
    use crate::batch2_state::Batch2State;
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3};
    use crate::routes_wave0::HostRuntimeState;

    use super::{
        BlobReadOutcome, CompareReconcileContext, MAX_COMPARE_RECONCILE_FILES,
        MAX_UNTRACKED_DIFF_FILE_BYTES, MAX_UNTRACKED_DIFF_FILES, PinnedGitBoundary, PinnedGitError,
        file_identity_from_metadata, git_show_blob_bytes, open_regular_under_root_no_follow,
        parse_ls_tree_blobs_z, parse_numstat_files_z, reconcile_compare_untracked_files,
        resolve_diff_repo_prefix_from_output, run_git_status_porcelain_z,
        split_unified_diff_by_file, verify_pinned_dir_identity,
    };

    #[tokio::test]
    async fn unblocked_checkpoint_and_restore_methods_reach_workbench_session_lookup() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-f4-studios-wb-{}", new_uuid()));
        fs::create_dir_all(&base).expect("mkdir base");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = b"{}";

        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: payload,
        };

        let cases = [
            (Method::POST, "/api/sessions/missing-session/checkpoints"),
            (Method::GET, "/api/sessions/missing-session/restore"),
        ];

        for (method, path) in &cases {
            let resp = try_handle_batch3(method, path, &ctx)
                .await
                .unwrap_or_else(|| {
                    panic!("expected workbench 404 response for {method} {path}, got None")
                });
            assert_eq!(
                resp.status(),
                StatusCode::NOT_FOUND,
                "unexpected status for {method} {path}"
            );
            let bytes = resp
                .into_body()
                .collect()
                .await
                .expect("collect body")
                .to_bytes();
            let body: Value = serde_json::from_slice(&bytes).expect("json body");
            assert_eq!(
                body["error"]["code"], "session_not_found",
                "unexpected error code for {method} {path}: {body}"
            );
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_uses_other_session_checkpoint_and_enforces_project_scope() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-compare-{}", new_uuid()));
        let repo = base.join("repo-a");
        let repo_b = base.join("repo-b");
        fs::create_dir_all(&repo).expect("mkdir repo-a");
        fs::create_dir_all(&repo_b).expect("mkdir repo-b");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(repo.join("file.txt"), "from-s1\n").expect("write s1");
        run_git(&["add", "file.txt"]);
        run_git(&["commit", "-m", "s1"]);
        let sha_s1 = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        fs::write(repo.join("file.txt"), "base\n").expect("write base");
        run_git(&["add", "file.txt"]);
        run_git(&["commit", "-m", "base"]);
        fs::write(repo.join("file.txt"), "from-s2\n").expect("write s2");

        let (proj_a, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-a",
                "path": repo.display().to_string()
            }))
            .expect("create proj-a");
        let (proj_b, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-b",
                "path": repo_b.display().to_string()
            }))
            .expect("create proj-b");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let s1_cp0 = crate::git_checkpoint::checkpoint_ref(&s1.id, 0);
        run_git(&["update-ref", &s1_cp0, &sha_s1]);
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let (s_other, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_b.id,
                    "role": "agent",
                    "cwd": repo_b.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_other");
        let cp_at = "2026-12-25T00:00:00Z";
        db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_s1, None, cp_at)
            .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", s2.id);

        let payload_ok = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx_ok = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload_ok,
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_ok)
            .await
            .expect("compare response");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "compare ok body: {body}");
        assert_eq!(
            body["scope"],
            serde_json::json!({ "kind": "compare", "sessionId": s1.id })
        );
        assert_eq!(
            body["against"],
            serde_json::json!({ "sessionId": s1.id, "index": 0, "at": cp_at })
        );
        let diff_text = body["diff"].as_str().expect("diff string");
        assert!(diff_text.contains("-from-s1"), "{diff_text}");
        assert!(diff_text.contains("+from-s2"), "{diff_text}");
        assert!(!diff_text.contains("-base"), "{diff_text}");

        let payload_other = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_other.id
        }))
        .expect("json");
        let ctx_other = Batch3Context {
            body: &payload_other,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_other)
            .await
            .expect("cross project response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "different_project", "{body}");

        let restricted_scope =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![proj_a.id.clone()]));
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted_scope,
            try_handle_batch3(&Method::POST, &route, &ctx_other),
        )
        .await
        .expect("scoped response");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "session_not_found", "{body}");

        let (s_no_cp, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_no_cp");
        let payload_no_cp = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_no_cp.id
        }))
        .expect("json");
        let ctx_no_cp = Batch3Context {
            body: &payload_no_cp,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_no_cp)
            .await
            .expect("no checkpoints response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "no_checkpoints", "{body}");

        let s_no_cp_id = s_no_cp.id.clone();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET runner_id = 'runner-other' WHERE id = ?1",
                af_desk_db::rusqlite::params![s_no_cp_id],
            )?;
            Ok(())
        })
        .expect("set runner_id");
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_no_cp)
            .await
            .expect("different runner response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "different_runner", "{body}");

        let nongit = base.join("nongit");
        fs::create_dir_all(&nongit).expect("mkdir nongit");
        let (s_nongit, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": nongit.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_nongit");
        let nongit_route = format!("/api/sessions/{}/diff", s_nongit.id);
        let restricted_a =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![proj_a.id.clone()]));
        for target_id in [s_other.id.as_str(), "missing-session-id"] {
            let payload_target = serde_json::to_vec(&serde_json::json!({
                "kind": "compare",
                "sessionId": target_id
            }))
            .expect("json");
            let ctx_target = Batch3Context {
                body: &payload_target,
                ..ctx_ok
            };
            let resp = crate::mobile_project_guard::with_request_scope(
                restricted_a.clone(),
                try_handle_batch3(&Method::POST, &nongit_route, &ctx_target),
            )
            .await
            .expect("nongit compare response");
            assert_eq!(resp.status(), StatusCode::NOT_FOUND, "target={target_id}");
            let body: Value = serde_json::from_slice(
                &resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes(),
            )
            .expect("json body");
            assert_eq!(body["error"]["code"], "session_not_found", "{body}");
        }

        let foreign_ref_payload = serde_json::to_vec(&serde_json::json!({
            "kind": "fromRef",
            "fromRef": s1_cp0
        }))
        .expect("json");
        let ctx_foreign_ref = Batch3Context {
            body: &foreign_ref_payload,
            ..ctx_ok
        };
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted_a.clone(),
            try_handle_batch3(&Method::POST, &route, &ctx_foreign_ref),
        )
        .await
        .expect("foreign fromRef response");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "forbidden", "{body}");

        let head_ref_payload = serde_json::to_vec(&serde_json::json!({
            "kind": "fromRef",
            "fromRef": "HEAD"
        }))
        .expect("json");
        let ctx_head_ref = Batch3Context {
            body: &head_ref_payload,
            ..ctx_ok
        };
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted_a.clone(),
            try_handle_batch3(&Method::POST, &route, &ctx_head_ref),
        )
        .await
        .expect("head fromRef response");
        assert_eq!(resp.status(), StatusCode::OK);

        let own_cp_ref = crate::git_checkpoint::checkpoint_ref(&s2.id, 0);
        run_git(&["update-ref", &own_cp_ref, &sha_s1]);
        let own_ref_payload = serde_json::to_vec(&serde_json::json!({
            "kind": "fromRef",
            "fromRef": own_cp_ref
        }))
        .expect("json");
        let ctx_own_ref = Batch3Context {
            body: &own_ref_payload,
            ..ctx_ok
        };
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted_a,
            try_handle_batch3(&Method::POST, &route, &ctx_own_ref),
        )
        .await
        .expect("own cp fromRef response");
        assert_eq!(resp.status(), StatusCode::OK);

        fs::write(repo.join("both.txt"), "cp-both\n").expect("write cp both");
        fs::write(repo.join("same.txt"), "cp-same\n").expect("write cp same");
        run_git(&["add", "both.txt", "same.txt"]);
        run_git(&["commit", "-m", "cp-untracked"]);
        let sha_cp_u = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        let s1_cp1 = crate::git_checkpoint::checkpoint_ref(&s1.id, 1);
        run_git(&["update-ref", &s1_cp1, &sha_cp_u]);
        run_git(&["rm", "--cached", "both.txt", "same.txt"]);
        run_git(&["commit", "-m", "drop-both-same-from-index"]);
        fs::write(repo.join("both.txt"), "wt-both\n").expect("write wt both");
        fs::write(repo.join("same.txt"), "cp-same\n").expect("write wt same");
        fs::write(repo.join("only_s2.txt"), "new-untracked\n").expect("write only_s2");
        db.insert_session_checkpoint(&s1.id, 1, &s1_cp1, &sha_cp_u, None, "2026-12-25T00:01:00Z")
            .expect("insert cp 1");
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_ok)
            .await
            .expect("compare untracked response");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        let diff_text = body["diff"].as_str().expect("diff str");
        assert!(diff_text.contains("-cp-both"), "{diff_text}");
        assert!(diff_text.contains("+wt-both"), "{diff_text}");
        assert!(diff_text.contains("+new-untracked"), "{diff_text}");
        assert!(!diff_text.contains("same.txt"), "{diff_text}");
        let files = body["files"].as_array().expect("files array");
        let both_entries: Vec<&Value> = files.iter().filter(|f| f["path"] == "both.txt").collect();
        assert_eq!(both_entries.len(), 1, "{files:?}");
        assert_eq!(both_entries[0]["change"], "modify", "{files:?}");
        let only_entries: Vec<&Value> = files
            .iter()
            .filter(|f| f["path"] == "only_s2.txt")
            .collect();
        assert_eq!(only_entries.len(), 1, "{files:?}");
        assert_eq!(only_entries[0]["change"], "add", "{files:?}");
        assert!(files.iter().all(|f| f["path"] != "same.txt"), "{files:?}");

        let missing_ref_payload = serde_json::to_vec(&serde_json::json!({
            "kind": "fromRef",
            "fromRef": "refs/heads/does-not-exist"
        }))
        .expect("json");
        let ctx_missing_ref = Batch3Context {
            body: &missing_ref_payload,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_missing_ref)
            .await
            .expect("missing ref diff response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "git_diff_failed", "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_reconciles_large_identical_and_over_cap_untracked_files() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-cmp-large-{}", new_uuid()));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        let big_content = "x".repeat(300 * 1024);
        let big_diff_old = "a".repeat(300 * 1024);
        let big_diff_new = "b".repeat(300 * 1024);
        fs::write(repo.join("big_same.txt"), &big_content).expect("write big_same");
        fs::write(repo.join("big_diff.txt"), &big_diff_old).expect("write big_diff");
        for i in 0..52 {
            fs::write(repo.join(format!("f{i:02}.txt")), format!("cp-{i:02}\n")).expect("write cp");
        }
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "cp-large-and-many"]);
        let sha_cp = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["rm", "--cached", "big_same.txt", "big_diff.txt"]);
        for i in 0..52 {
            run_git(&["rm", "--cached", &format!("f{i:02}.txt")]);
        }
        run_git(&["commit", "-m", "drop-from-index"]);
        fs::write(repo.join("big_same.txt"), &big_content).expect("rewrite big_same");
        fs::write(repo.join("big_diff.txt"), &big_diff_new).expect("rewrite big_diff");
        for i in 0..52 {
            fs::write(
                repo.join(format!("f{i:02}.txt")),
                format!("wt-{i:02}\nextra-{i:02}\n"),
            )
            .expect("write wt");
        }

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-large",
                "path": repo.display().to_string()
            }))
            .expect("create proj");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let s1_cp0 = crate::git_checkpoint::checkpoint_ref(&s1.id, 0);
        run_git(&["update-ref", &s1_cp0, &sha_cp]);
        db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_cp, None, "2026-12-25T00:00:00Z")
            .expect("insert cp");

        let big_diff_oid = run_git(&["rev-parse", &format!("{s1_cp0}:big_diff.txt")])
            .trim()
            .to_string();
        assert!(matches!(
            git_show_blob_bytes(
                &repo,
                &big_diff_oid,
                Some((MAX_UNTRACKED_DIFF_FILE_BYTES + 1) as u64)
            )
            .await,
            BlobReadOutcome::Oversized
        ));
        assert!(matches!(
            git_show_blob_bytes(&repo, &big_diff_oid, Some(10)).await,
            BlobReadOutcome::Oversized
        ));
        assert!(matches!(
            git_show_blob_bytes(&repo, &big_diff_oid, None).await,
            BlobReadOutcome::Oversized
        ));
        assert!(matches!(
            git_show_blob_bytes(&repo, "not-a-valid-oid", Some(10)).await,
            BlobReadOutcome::Failed
        ));

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };
        let route = format!("/api/sessions/{}/diff", s2.id);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare large response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        let files = body["files"].as_array().expect("files array");
        for oversized_name in ["big_same.txt", "big_diff.txt"] {
            let row = files
                .iter()
                .find(|f| f["path"] == oversized_name)
                .unwrap_or_else(|| panic!("{oversized_name} row missing"));
            assert_eq!(row["change"], "modify", "{row}");
            assert_eq!(row["binary"], true, "{row}");
            assert_eq!(row["additions"], 0, "{row}");
            assert_eq!(row["deletions"], 0, "{row}");
            let patch = row["patch"].as_str().expect("oversized patch str");
            assert!(
                patch.contains("Comparison omitted (file exceeds 262144 byte limit)"),
                "{oversized_name}: {patch}"
            );
        }
        let patched_count = files
            .iter()
            .filter(|f| f["patch"].as_str().is_some_and(|p| !p.is_empty()))
            .count();
        assert_eq!(patched_count, MAX_UNTRACKED_DIFF_FILES, "{files:?}");
        for i in 0..52 {
            let name = format!("f{i:02}.txt");
            let matches: Vec<&Value> = files.iter().filter(|f| f["path"] == name).collect();
            assert_eq!(matches.len(), 1, "expected single entry for {name}");
            assert_eq!(
                matches[0]["change"], "modify",
                "{name} must not remain a fake delete"
            );
            assert_eq!(matches[0]["additions"], 2, "{name}: {}", matches[0]);
            assert_eq!(matches[0]["deletions"], 1, "{name}: {}", matches[0]);
            assert_eq!(matches[0]["binary"], false, "{name}: {}", matches[0]);
            if i >= 48 {
                assert_eq!(matches[0]["patch"], "", "{name}: {}", matches[0]);
            }
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_in_subdirectory_does_not_duplicate_overlapping_untracked_files() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-cmp-sub-{}", new_uuid()));
        let repo = base.join("repo");
        let sub = repo.join("sub");
        fs::create_dir_all(&sub).expect("mkdir sub");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(sub.join("both.txt"), "cp-sub-both\n").expect("write both");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "cp-sub"]);
        let sha_cp = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["rm", "--cached", "sub/both.txt"]);
        run_git(&["commit", "-m", "drop-sub-both"]);
        fs::write(sub.join("both.txt"), "wt-sub-both\n").expect("rewrite both");
        fs::write(sub.join("only.txt"), "wt-sub-only\n").expect("write only");

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-sub",
                "path": sub.display().to_string()
            }))
            .expect("create proj");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": sub.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": sub.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let s1_cp0 = crate::git_checkpoint::checkpoint_ref(&s1.id, 0);
        run_git(&["update-ref", &s1_cp0, &sha_cp]);
        db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_cp, None, "2026-12-25T00:00:00Z")
            .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };
        let route = format!("/api/sessions/{}/diff", s2.id);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare sub response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        let diff_text = body["diff"].as_str().expect("diff str");
        assert!(diff_text.contains("-cp-sub-both"), "{diff_text}");
        assert!(diff_text.contains("+wt-sub-both"), "{diff_text}");
        assert!(diff_text.contains("+wt-sub-only"), "{diff_text}");
        let files = body["files"].as_array().expect("files array");
        let both_rows: Vec<&Value> = files
            .iter()
            .filter(|f| f["path"] == "sub/both.txt")
            .collect();
        assert_eq!(both_rows.len(), 1, "{files:?}");
        assert_eq!(both_rows[0]["change"], "modify", "{files:?}");
        let only_rows: Vec<&Value> = files
            .iter()
            .filter(|f| f["path"] == "sub/only.txt")
            .collect();
        assert_eq!(only_rows.len(), 1, "{files:?}");
        assert_eq!(only_rows[0]["change"], "add", "{files:?}");
        assert_eq!(files.len(), 2, "{files:?}");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn diff_prefix_resolution_fails_closed_for_scoped_mobile() {
        use std::os::unix::process::ExitStatusExt;

        let err_out = resolve_diff_repo_prefix_from_output(Err("spawn failed".to_string()), true);
        assert!(matches!(
            err_out,
            Err((StatusCode::INTERNAL_SERVER_ERROR, "git_prefix_failed", _))
        ));

        let nonzero = std::process::Output {
            status: std::process::ExitStatus::from_raw(128 << 8),
            stdout: Vec::new(),
            stderr: b"fatal: bad repo".to_vec(),
        };
        assert!(matches!(
            resolve_diff_repo_prefix_from_output(Ok(nonzero), true),
            Err((StatusCode::INTERNAL_SERVER_ERROR, "git_prefix_failed", _))
        ));

        let bad_utf8 = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: vec![0xff, 0xfe],
            stderr: Vec::new(),
        };
        assert!(matches!(
            resolve_diff_repo_prefix_from_output(Ok(bad_utf8), true),
            Err((StatusCode::INTERNAL_SERVER_ERROR, "git_prefix_failed", _))
        ));

        let sub_ok = std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: b"apps/a/\n".to_vec(),
            stderr: Vec::new(),
        };
        assert_eq!(
            resolve_diff_repo_prefix_from_output(Ok(sub_ok), true).expect("scoped sub ok"),
            ("apps/a/".to_string(), true)
        );
    }

    #[cfg(unix)]
    #[test]
    fn open_regular_under_root_no_follow_rejects_intermediate_symlink_and_traversal() {
        let base = std::env::temp_dir().join(format!("af-wb-nofollow-{}", new_uuid()));
        let workdir = base.join("wt");
        let outside = base.join("outside");
        let real = workdir.join("real");
        fs::create_dir_all(&real).expect("mkdir real");
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("secret.txt"), "top-secret\n").expect("write secret");
        fs::write(real.join("ok.txt"), "safe\n").expect("write ok");
        std::os::unix::fs::symlink(&outside, workdir.join("link_dir")).expect("symlink dir");
        std::os::unix::fs::symlink(outside.join("secret.txt"), real.join("leaf_link"))
            .expect("symlink leaf");

        let (root_handle, _) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&workdir)
                .expect("open root");
        assert!(open_regular_under_root_no_follow(&root_handle, "real/ok.txt").is_some());
        assert!(open_regular_under_root_no_follow(&root_handle, "link_dir/secret.txt").is_none());
        assert!(open_regular_under_root_no_follow(&root_handle, "real/leaf_link").is_none());
        assert!(open_regular_under_root_no_follow(&root_handle, "../outside/secret.txt").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_fails_closed_when_other_session_workdir_unresolvable() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-cmp-missing-{}", new_uuid()));
        let repo = base.join("repo");
        let deleted_wt = base.join("deleted-wt");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(repo.join("file.txt"), "base\n").expect("write base");
        run_git(&["add", "file.txt"]);
        run_git(&["commit", "-m", "base"]);
        let sha_base = run_git(&["rev-parse", "HEAD"]).trim().to_string();

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-missing",
                "path": repo.display().to_string()
            }))
            .expect("create proj");
        let (s_other, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": deleted_wt.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_other");
        let s_other_cp = crate::git_checkpoint::checkpoint_ref(&s_other.id, 0);
        run_git(&["update-ref", &s_other_cp, &sha_base]);
        db.insert_session_checkpoint(
            &s_other.id,
            0,
            &s_other_cp,
            &sha_base,
            None,
            "2026-12-25T00:00:00Z",
        )
        .expect("insert cp");
        let (s_cur, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_cur");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let issued = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-test".to_string(),
            crate::http_primitives::SCOPE_MOBILE_READONLY.to_string(),
        );
        let exchanged = b2
            .exchange_pair_code(crate::batch2_state::PairExchangeInput {
                code: issued.code,
                device_name: "ro-missing".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(crate::http_primitives::SCOPE_MOBILE_READONLY.to_string()),
                env: Some("env-test".to_string()),
                host: Some("127.0.0.1".to_string()),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: Some(vec![proj.id.clone()]),
                requested_platforms: None,
            })
            .expect("exchange pair code");
        assert!(
            b2.set_mobile_session_allowed_projects(&exchanged.session_id, vec![proj.id.clone()])
        );
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_other.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: crate::http_primitives::SCOPE_MOBILE_READONLY,
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: Some(&exchanged.session_token),
            raw_query: None,
            body: &payload,
        };
        let route = format!("/api/sessions/{}/diff", s_cur.id);
        let restricted =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![proj.id.clone()]));
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted,
            try_handle_batch3(&Method::POST, &route, &ctx),
        )
        .await
        .expect("compare missing other cwd response");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "project_forbidden", "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn scoped_monorepo_diff_ignores_diff_relative_git_config() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-diff-rel-{}", new_uuid()));
        let mono = base.join("mono");
        let proj_a = mono.join("proj_a");
        let proj_b = mono.join("proj_b");
        fs::create_dir_all(&proj_a).expect("mkdir proj_a");
        fs::create_dir_all(&proj_b).expect("mkdir proj_b");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&mono)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        run_git(&["config", "diff.relative", "true"]);
        fs::write(proj_a.join("a.txt"), "base-a\n").expect("write base a");
        fs::write(proj_b.join("b.txt"), "base-b\n").expect("write base b");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);
        let sha_init = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        fs::write(proj_a.join("a.txt"), "edit-a\n").expect("edit a");
        fs::write(proj_a.join("a_new.txt"), "new-a\n").expect("new a");
        fs::write(proj_b.join("b.txt"), "secret-b-edit\n").expect("edit b");
        fs::write(proj_b.join("b_new.txt"), "secret-b-new\n").expect("new b");

        let (pa, _) = db
            .create_project(&serde_json::json!({
                "name": "mono-a",
                "path": proj_a.display().to_string()
            }))
            .expect("create pa");
        db.create_project(&serde_json::json!({
            "name": "mono-b",
            "path": proj_b.display().to_string()
        }))
        .expect("create pb");
        let (s_cp, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": pa.id,
                    "role": "agent",
                    "cwd": proj_a.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_cp");
        let cp_ref = crate::git_checkpoint::checkpoint_ref(&s_cp.id, 0);
        run_git(&["update-ref", &cp_ref, &sha_init]);
        db.insert_session_checkpoint(
            &s_cp.id,
            0,
            &cp_ref,
            &sha_init,
            None,
            "2026-12-25T00:00:00Z",
        )
        .expect("insert cp");
        let (s_a, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": pa.id,
                    "role": "agent",
                    "cwd": proj_a.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_a");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let issued = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-test".to_string(),
            crate::http_primitives::SCOPE_MOBILE_READONLY.to_string(),
        );
        let exchanged = b2
            .exchange_pair_code(crate::batch2_state::PairExchangeInput {
                code: issued.code,
                device_name: "ro-mono".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(crate::http_primitives::SCOPE_MOBILE_READONLY.to_string()),
                env: Some("env-test".to_string()),
                host: Some("127.0.0.1".to_string()),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: Some(vec![pa.id.clone()]),
                requested_platforms: None,
            })
            .expect("exchange pair code");
        assert!(b2.set_mobile_session_allowed_projects(&exchanged.session_id, vec![pa.id.clone()]));
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let restricted =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![pa.id.clone()]));
        let route = format!("/api/sessions/{}/diff", s_a.id);

        for req in [
            serde_json::json!({}),
            serde_json::json!({ "kind": "compare", "sessionId": s_cp.id }),
        ] {
            let payload = serde_json::to_vec(&req).expect("json");
            let ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &base,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: crate::http_primitives::SCOPE_MOBILE_READONLY,
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: Some(&exchanged.session_token),
                raw_query: None,
                body: &payload,
            };
            let resp = crate::mobile_project_guard::with_request_scope(
                restricted.clone(),
                try_handle_batch3(&Method::POST, &route, &ctx),
            )
            .await
            .expect("diff response");
            assert_eq!(resp.status(), StatusCode::OK, "req={req}");
            let body: Value = serde_json::from_slice(
                &resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes(),
            )
            .expect("json body");
            let files = body["files"].as_array().expect("files array");
            let paths: Vec<&str> = files.iter().filter_map(|f| f["path"].as_str()).collect();
            assert_eq!(paths, vec!["proj_a/a.txt", "proj_a/a_new.txt"], "{body}");
            let serialized = body.to_string();
            assert!(!serialized.contains("proj_b/"), "{serialized}");
            assert!(!serialized.contains("secret-b"), "{serialized}");
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_ls_tree_blobs_z_ignores_symlinks_and_accepts_regular_modes() {
        let oid_reg = "1111111111111111111111111111111111111111";
        let oid_exec = "2222222222222222222222222222222222222222";
        let oid_link = "3333333333333333333333333333333333333333";
        let raw = format!(
            "100644 blob {oid_reg}      12\tregular.txt\0\
             100755 blob {oid_exec}      34\trun.sh\0\
             120000 blob {oid_link}       8\tlink.txt\0"
        );
        let blobs = parse_ls_tree_blobs_z(raw.as_bytes());
        assert_eq!(blobs.get("regular.txt"), Some(&(oid_reg.to_string(), 12)));
        assert_eq!(blobs.get("run.sh"), Some(&(oid_exec.to_string(), 34)));
        assert!(!blobs.contains_key("link.txt"));
    }

    #[test]
    fn parse_numstat_files_z_preserves_special_paths_and_renames() {
        let raw = b"1\t2\tspecial\t\"name\".rs\x003\t4\t\0old\tname.rs\0new\tname.rs\0";
        let files = parse_numstat_files_z(raw, "");
        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(files[0]["path"], "special\t\"name\".rs");
        assert_eq!(files[0]["additions"], 1);
        assert_eq!(files[0]["deletions"], 2);
        assert_eq!(files[1]["path"], "new\tname.rs");
        assert_eq!(files[1]["previousPath"], "old\tname.rs");
        assert_eq!(files[1]["change"], "rename");
    }

    #[test]
    fn split_and_numstat_z_match_git_c_quoted_paths() {
        let diff_text = concat!(
            "diff --git \"a/sp\\t\\\"q\\\"\\\\\\355\\225\\234.rs\" \"b/sp\\t\\\"q\\\"\\\\\\355\\225\\234.rs\"\n",
            "deleted file mode 100644\n",
            "--- \"a/sp\\t\\\"q\\\"\\\\\\355\\225\\234.rs\"\n",
            "+++ /dev/null\n",
            "@@ -1 +0,0 @@\n",
            "-old\n",
            "diff --git \"a/line\\ntwo.rs\" \"b/line\\ntwo.rs\"\n",
            "--- \"a/line\\ntwo.rs\"\n",
            "+++ \"b/line\\ntwo.rs\"\n",
            "@@ -1 +1 @@\n",
            "-a\n",
            "+b\n",
        );
        let chunks = split_unified_diff_by_file(diff_text);
        let paths: Vec<&str> = chunks.iter().map(|(p, _, _)| p.as_str()).collect();
        assert_eq!(paths, vec!["sp\t\"q\"\\한.rs", "line\ntwo.rs"]);
        let raw_numstat = b"0\t1\tsp\t\"q\"\\\xed\x95\x9c.rs\x001\t1\tline\ntwo.rs\x00";
        let files = parse_numstat_files_z(raw_numstat, diff_text);
        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(files[0]["path"], "sp\t\"q\"\\한.rs");
        assert_eq!(files[0]["change"], "delete");
        assert!(
            files[0]["patch"]
                .as_str()
                .is_some_and(|p| p.contains("-old"))
        );
        assert_eq!(files[1]["path"], "line\ntwo.rs");
        assert_eq!(files[1]["change"], "modify");
        assert!(files[1]["patch"].as_str().is_some_and(|p| p.contains("+b")));
    }

    #[cfg(unix)]
    #[test]
    fn verify_pinned_dir_identity_rejects_swapped_directory_and_symlink() {
        let base = std::env::temp_dir().join(format!("af-wb-id-check-{}", new_uuid()));
        let target = base.join("wt");
        let moved = base.join("wt-moved");
        let other = base.join("other");
        fs::create_dir_all(&target).expect("mkdir target");
        fs::create_dir_all(&other).expect("mkdir other");
        let (handle, resolved) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&target)
                .expect("open target");
        let expected = handle.identity().expect("identity");
        assert!(verify_pinned_dir_identity(&resolved, expected));

        fs::rename(&target, &moved).expect("rename target");
        fs::create_dir_all(&target).expect("recreate target");
        assert!(!verify_pinned_dir_identity(&resolved, expected));

        fs::remove_dir_all(&target).expect("remove recreated target");
        std::os::unix::fs::symlink(&other, &target).expect("symlink target");
        assert!(!verify_pinned_dir_identity(&resolved, expected));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn split_unified_diff_by_file_parses_quoted_plus_header_and_stops_at_hunk_start() {
        let diff_text = concat!(
            "diff --git \"a/file with space.rs\" \"b/file with space.rs\"\n",
            "index 1111111..2222222 100644\n",
            "--- \"a/file with space.rs\"\n",
            "+++ \"b/file with space.rs\"\n",
            "@@ -1 +1 @@\n",
            "+++ b/fake.rs\n",
            "diff --git \"a/sp\\tname.rs\" \"b/sp\\tname.rs\"\n",
            "index 1111111..2222222 100644\n",
            "--- \"a/sp\\tname.rs\"\t\n",
            "+++ \"b/sp\\tname.rs\"\t\n",
            "@@ -1 +1 @@\n",
            "+line\n",
            "diff --git a/real.rs b/real.rs\n",
            "index 1111111..2222222 100644\n",
            "@@ -1 +1 @@\n",
            "+++ b/hijack.rs\n",
            "diff --git \"a/del space.rs\" \"b/del space.rs\"\n",
            "deleted file mode 100644\n",
            "index 1111111..0000000\n",
            "--- \"a/del space.rs\"\n",
            "+++ /dev/null\n",
            "@@ -1 +0,0 @@\n",
            "+++ b/hijack.rs\n",
            "diff --git \"a/src space.rs\" \"b/moved file.rs\"\n",
            "similarity index 100%\n",
            "rename from \"src space.rs\"\n",
            "rename to \"moved file.rs\"\n",
            "@@ -1 +1 @@\n",
            "+++ b/hijack.rs\n",
        );
        let chunks = split_unified_diff_by_file(diff_text);
        let paths: Vec<&str> = chunks.iter().map(|(p, _, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "file with space.rs",
                "sp\tname.rs",
                "real.rs",
                "del space.rs",
                "moved file.rs",
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pinned_git_boundary_verifies_git_dir_symlink_and_worktree_gitfile_tamper() {
        let base = std::env::temp_dir().join(format!("af-wb-pinned-git-{}", new_uuid()));
        let repo = base.join("repo");
        let wt = base.join("wt");
        let dot_git_moved = base.join("dot-git-moved");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |cwd: &std::path::Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(cwd)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&repo, &["init"]);
        fs::write(repo.join("a.txt"), "one\n").expect("write a");
        run_git(&repo, &["add", "a.txt"]);
        run_git(&repo, &["commit", "-m", "init"]);
        fs::write(repo.join("a.txt"), "two\n").expect("modify a");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "wt-branch",
                &wt.display().to_string(),
                "HEAD",
            ],
        );

        let (repo_handle, repo_resolved) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&repo)
                .expect("open repo");
        let boundary = PinnedGitBoundary::open_and_verify(repo_resolved, repo_handle)
            .await
            .expect("open repo boundary");
        assert!(run_git_status_porcelain_z(&boundary).await.is_ok());
        assert!(
            boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await
                .is_ok()
        );

        let dot_git = boundary.toplevel.join(".git");
        fs::rename(&dot_git, &dot_git_moved).expect("move .git");
        std::os::unix::fs::symlink(&dot_git_moved, &dot_git).expect("symlink .git");
        assert!(matches!(
            boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        assert!(matches!(
            boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::remove_file(&dot_git).expect("remove symlink .git");
        fs::rename(&dot_git_moved, &dot_git).expect("restore .git");
        assert!(boundary.verify().await.is_ok());

        let repo_commondir = boundary.git_dir.join("commondir");
        let other_common = base.join("other-common");
        fs::create_dir_all(&other_common).expect("mkdir other-common");
        fs::write(&repo_commondir, format!("{}\n", other_common.display()))
            .expect("plant commondir");
        assert!(matches!(
            boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::remove_file(&repo_commondir).expect("remove planted commondir");
        assert!(boundary.verify().await.is_ok());

        let (wt_handle, wt_resolved) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&wt)
                .expect("open wt");
        let wt_boundary = PinnedGitBoundary::open_and_verify(wt_resolved, wt_handle)
            .await
            .expect("open wt boundary");
        assert!(wt_boundary.verify().await.is_ok());
        assert!(
            wt_boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await
                .is_ok()
        );

        let wt_commondir = wt_boundary.git_dir.join("commondir");
        let wt_commondir_backup = base.join("wt-commondir-backup");
        let wt_commondir_bytes = fs::read(&wt_commondir).expect("read wt commondir");
        let wt_commondir_orig_id =
            file_identity_from_metadata(&fs::metadata(&wt_commondir).expect("stat wt commondir"));

        fs::rename(&wt_commondir, &wt_commondir_backup).expect("backup wt commondir");
        fs::write(&wt_commondir, &wt_commondir_bytes).expect("replace commondir inode");
        assert!(matches!(
            wt_boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        assert!(matches!(
            wt_boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::rename(&wt_commondir_backup, &wt_commondir).expect("restore wt commondir");
        assert!(wt_boundary.verify().await.is_ok());

        let wt_commondir_target = base.join("wt-commondir-target");
        fs::write(&wt_commondir_target, &wt_commondir_bytes).expect("write commondir target");
        fs::rename(&wt_commondir, &wt_commondir_backup).expect("backup wt commondir");
        std::os::unix::fs::symlink(&wt_commondir_target, &wt_commondir)
            .expect("symlink wt commondir");
        assert!(matches!(
            wt_boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        assert!(matches!(
            wt_boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::remove_file(&wt_commondir).expect("remove symlink wt commondir");
        fs::rename(&wt_commondir_backup, &wt_commondir).expect("restore wt commondir");
        assert!(wt_boundary.verify().await.is_ok());

        {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&wt_commondir)
                .expect("open wt commondir in-place");
            f.write_all(format!("{}\n", other_common.display()).as_bytes())
                .expect("overwrite wt commondir target");
        }
        assert_eq!(
            file_identity_from_metadata(&fs::metadata(&wt_commondir).expect("stat wt commondir")),
            wt_commondir_orig_id
        );
        assert!(matches!(
            wt_boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        assert!(matches!(
            wt_boundary
                .run_readonly(&["diff", "--no-relative", "--numstat", "-z", "HEAD"])
                .await,
            Err(PinnedGitError::Changed(_))
        ));
        {
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&wt_commondir)
                .expect("reopen wt commondir in-place");
            f.write_all(&wt_commondir_bytes)
                .expect("restore wt commondir content");
        }
        assert_eq!(
            file_identity_from_metadata(&fs::metadata(&wt_commondir).expect("stat wt commondir")),
            wt_commondir_orig_id
        );
        assert!(wt_boundary.verify().await.is_ok());

        let wt_dot_git = wt_boundary.toplevel.join(".git");
        let wt_gitfile_backup = base.join("wt-gitfile-backup");
        let wt_gitfile_bytes = fs::read(&wt_dot_git).expect("read gitfile");
        fs::rename(&wt_dot_git, &wt_gitfile_backup).expect("backup gitfile");
        fs::write(&wt_dot_git, &wt_gitfile_bytes).expect("replace gitfile inode");
        assert!(matches!(
            wt_boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::rename(&wt_gitfile_backup, &wt_dot_git).expect("restore gitfile");
        assert!(wt_boundary.verify().await.is_ok());

        let wt_gitfile_link = base.join("wt-gitfile-target");
        fs::write(&wt_gitfile_link, &wt_gitfile_bytes).expect("write gitfile target");
        fs::rename(&wt_dot_git, &wt_gitfile_backup).expect("backup gitfile");
        std::os::unix::fs::symlink(&wt_gitfile_link, &wt_dot_git).expect("symlink gitfile");
        assert!(matches!(
            wt_boundary.verify().await,
            Err(PinnedGitError::Changed(_))
        ));
        fs::remove_file(&wt_dot_git).expect("remove symlink gitfile");
        fs::rename(&wt_gitfile_backup, &wt_dot_git).expect("restore gitfile");
        assert!(wt_boundary.verify().await.is_ok());

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn reconcile_compare_untracked_files_propagates_truncated_independently_of_policy_check()
    {
        let base = std::env::temp_dir().join(format!("af-wb-reconcile-trunc-{}", new_uuid()));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(repo.join("mod.rs"), "fn old_fn() {}\n").expect("write mod.rs");
        fs::write(repo.join("note.txt"), "old text\n").expect("write note.txt");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "cp"]);
        let sha_cp = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["rm", "--cached", "mod.rs", "note.txt"]);
        run_git(&["commit", "-m", "drop"]);
        fs::write(repo.join("mod.rs"), "fn new_fn() {}\n").expect("rewrite mod.rs");
        fs::write(repo.join("note.txt"), "new text\n").expect("rewrite note.txt");

        let (handle, resolved) =
            af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(&repo)
                .expect("open repo");
        let boundary = PinnedGitBoundary::open_and_verify(resolved, handle)
            .await
            .expect("open boundary");

        let rs_diff_seed = "diff --git a/mod.rs b/mod.rs\ndeleted file mode 100644\n--- a/mod.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-fn old_fn() {}\n";
        let mut diff_text = rs_diff_seed.to_string();
        let mut files = vec![serde_json::json!({
            "path": "mod.rs",
            "change": "delete",
            "additions": 0,
            "deletions": 1,
            "binary": false,
            "patch": rs_diff_seed,
        })];
        let mut budget_used = MAX_UNTRACKED_DIFF_FILES;
        let truncated_on = reconcile_compare_untracked_files(
            CompareReconcileContext {
                boundary: &boundary,
                use_toplevel: false,
                target_ref: &sha_cp,
                track_policy_truncation: true,
            },
            &mut diff_text,
            &mut files,
            &mut budget_used,
        )
        .await
        .expect("reconcile rs policy on");
        assert!(truncated_on);
        assert_eq!(files[0]["change"], "modify");
        assert_eq!(files[0]["patch"], "");

        let mut diff_text_off = rs_diff_seed.to_string();
        let mut files_off = vec![serde_json::json!({
            "path": "mod.rs",
            "change": "delete",
            "additions": 0,
            "deletions": 1,
            "binary": false,
            "patch": rs_diff_seed,
        })];
        let mut budget_off = MAX_UNTRACKED_DIFF_FILES;
        let truncated_off = reconcile_compare_untracked_files(
            CompareReconcileContext {
                boundary: &boundary,
                use_toplevel: false,
                target_ref: &sha_cp,
                track_policy_truncation: false,
            },
            &mut diff_text_off,
            &mut files_off,
            &mut budget_off,
        )
        .await
        .expect("reconcile rs policy off");
        assert!(!truncated_off);

        let txt_diff_seed = "diff --git a/note.txt b/note.txt\ndeleted file mode 100644\n--- a/note.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-old text\n";
        let mut diff_text_txt = txt_diff_seed.to_string();
        let mut files_txt = vec![serde_json::json!({
            "path": "note.txt",
            "change": "delete",
            "additions": 0,
            "deletions": 1,
            "binary": false,
            "patch": txt_diff_seed,
        })];
        let mut budget_txt = MAX_UNTRACKED_DIFF_FILES;
        let truncated_txt = reconcile_compare_untracked_files(
            CompareReconcileContext {
                boundary: &boundary,
                use_toplevel: false,
                target_ref: &sha_cp,
                track_policy_truncation: true,
            },
            &mut diff_text_txt,
            &mut files_txt,
            &mut budget_txt,
        )
        .await
        .expect("reconcile txt policy on");
        assert!(!truncated_txt);

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_marks_entries_past_reconcile_cap_as_omitted_not_delete() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-reconcile-cap-{}", new_uuid()));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        let total = MAX_COMPARE_RECONCILE_FILES + 1;
        for i in 0..total {
            fs::write(
                repo.join(format!("cap_{i:03}.rs")),
                format!("fn c{i:03}() {{}}\n"),
            )
            .expect("write cp");
        }
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "cp-many"]);
        let sha_cp = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["rm", "-r", "--cached", "."]);
        run_git(&["commit", "-m", "untrack-many"]);
        for i in 0..total {
            fs::write(
                repo.join(format!("cap_{i:03}.rs")),
                format!("fn c{i:03}() {{ let _v = {i}; }}\n"),
            )
            .expect("write wt");
        }

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-reconcile-cap",
                "path": repo.display().to_string(),
                "noCommentPolicy": true
            }))
            .expect("create proj");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let s1_cp0 = crate::git_checkpoint::checkpoint_ref(&s1.id, 0);
        run_git(&["update-ref", &s1_cp0, &sha_cp]);
        db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_cp, None, "2026-12-25T00:00:00Z")
            .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };
        let route = format!("/api/sessions/{}/diff", s2.id);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare cap response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        let files = body["files"].as_array().expect("files array");
        let last_name = format!("cap_{MAX_COMPARE_RECONCILE_FILES:03}.rs");
        let last_row = files
            .iter()
            .find(|f| f["path"] == last_name)
            .expect("overflow row");
        assert_eq!(last_row["change"], "modify", "{last_row}");
        assert_eq!(last_row["binary"], true, "{last_row}");
        assert!(
            last_row["patch"].as_str().is_some_and(
                |p| p.contains("Comparison omitted (compare reconcile limit exceeded)")
            ),
            "{last_row}"
        );
        assert_eq!(body["commentPolicy"]["truncated"], true, "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn scoped_monorepo_diff_rejects_root_and_unregistered_sibling_folder() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-mono-escape-{}", new_uuid()));
        let mono = base.join("mono");
        let proj_a = mono.join("proj_a");
        let proj_a_evil = mono.join("proj_a_evil");
        let proj_b = mono.join("proj_b");
        fs::create_dir_all(&proj_a).expect("mkdir proj_a");
        fs::create_dir_all(&proj_a_evil).expect("mkdir proj_a_evil");
        fs::create_dir_all(&proj_b).expect("mkdir proj_b");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&mono)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(proj_a.join("a.txt"), "a\n").expect("write a");
        fs::write(proj_a_evil.join("evil.txt"), "evil\n").expect("write evil");
        fs::write(proj_b.join("b.txt"), "b\n").expect("write b");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);
        let sha_init = run_git(&["rev-parse", "HEAD"]).trim().to_string();

        let (pa, _) = db
            .create_project(&serde_json::json!({
                "name": "mono-a-only",
                "path": proj_a.display().to_string()
            }))
            .expect("create pa");
        let (s_valid, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": pa.id,
                    "role": "agent",
                    "cwd": proj_a.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_valid");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let issued = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-test".to_string(),
            crate::http_primitives::SCOPE_MOBILE_READONLY.to_string(),
        );
        let exchanged = b2
            .exchange_pair_code(crate::batch2_state::PairExchangeInput {
                code: issued.code,
                device_name: "ro-mono-escape".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(crate::http_primitives::SCOPE_MOBILE_READONLY.to_string()),
                env: Some("env-test".to_string()),
                host: Some("127.0.0.1".to_string()),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: Some(vec![pa.id.clone()]),
                requested_platforms: None,
            })
            .expect("exchange pair code");
        assert!(b2.set_mobile_session_allowed_projects(&exchanged.session_id, vec![pa.id.clone()]));
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let restricted =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![pa.id.clone()]));

        for bad_cwd in [&mono, &proj_b, &proj_a_evil] {
            let (s_bad, _) = db
                .create_session(
                    &serde_json::json!({
                        "projectId": pa.id,
                        "role": "agent",
                        "cwd": bad_cwd.display().to_string()
                    }),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .expect("create s_bad");
            let bad_cp = crate::git_checkpoint::checkpoint_ref(&s_bad.id, 0);
            run_git(&["update-ref", &bad_cp, &sha_init]);
            db.insert_session_checkpoint(
                &s_bad.id,
                0,
                &bad_cp,
                &sha_init,
                None,
                "2026-12-25T00:00:00Z",
            )
            .expect("insert cp");

            let bad_route = format!("/api/sessions/{}/diff", s_bad.id);
            let empty_payload = serde_json::to_vec(&serde_json::json!({})).expect("json");
            let ctx_bad = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &base,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: crate::http_primitives::SCOPE_MOBILE_READONLY,
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: Some(&exchanged.session_token),
                raw_query: None,
                body: &empty_payload,
            };
            let resp = crate::mobile_project_guard::with_request_scope(
                restricted.clone(),
                try_handle_batch3(&Method::POST, &bad_route, &ctx_bad),
            )
            .await
            .expect("bad cwd diff response");
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "cwd={bad_cwd:?}");
            let body: Value = serde_json::from_slice(
                &resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes(),
            )
            .expect("json body");
            assert_eq!(body["error"]["code"], "project_forbidden", "{body}");

            let valid_route = format!("/api/sessions/{}/diff", s_valid.id);
            let cmp_payload = serde_json::to_vec(&serde_json::json!({
                "kind": "compare",
                "sessionId": s_bad.id
            }))
            .expect("json");
            let ctx_cmp = Batch3Context {
                body: &cmp_payload,
                ..ctx_bad
            };
            let resp = crate::mobile_project_guard::with_request_scope(
                restricted.clone(),
                try_handle_batch3(&Method::POST, &valid_route, &ctx_cmp),
            )
            .await
            .expect("compare bad cwd response");
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "cmp cwd={bad_cwd:?}");
            let body: Value = serde_json::from_slice(
                &resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes(),
            )
            .expect("json body");
            assert_eq!(body["error"]["code"], "project_forbidden", "{body}");
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_shares_patch_budget_and_propagates_comment_policy_truncation() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-shared-budget-{}", new_uuid()));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        for i in 0..30 {
            fs::write(
                repo.join(format!("mod_{i:02}.rs")),
                format!("fn m{i:02}() {{}}\n"),
            )
            .expect("write mod cp");
        }
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "cp"]);
        let sha_cp = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        for i in 0..30 {
            run_git(&["rm", "--cached", &format!("mod_{i:02}.rs")]);
        }
        run_git(&["commit", "-m", "untrack"]);
        for i in 0..25 {
            fs::write(
                repo.join(format!("add_{i:02}.rs")),
                format!("fn a{i:02}() {{}}\n"),
            )
            .expect("write add");
        }
        for i in 0..30 {
            fs::write(
                repo.join(format!("mod_{i:02}.rs")),
                format!("fn m{i:02}() {{ let _x = {i}; }}\n"),
            )
            .expect("write mod wt");
        }

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-budget",
                "path": repo.display().to_string(),
                "noCommentPolicy": true
            }))
            .expect("create proj");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let s1_cp0 = crate::git_checkpoint::checkpoint_ref(&s1.id, 0);
        run_git(&["update-ref", &s1_cp0, &sha_cp]);
        db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_cp, None, "2026-12-25T00:00:00Z")
            .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };
        let route = format!("/api/sessions/{}/diff", s2.id);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare budget response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        let files = body["files"].as_array().expect("files array");
        let patched_count = files
            .iter()
            .filter(|f| f["patch"].as_str().is_some_and(|p| !p.is_empty()))
            .count();
        assert_eq!(patched_count, MAX_UNTRACKED_DIFF_FILES, "{files:?}");
        assert_eq!(body["commentPolicy"]["truncated"], true, "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn worktree_retirement_blocks_session_git_commit_and_push_while_retiring() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wt-commit-{}", new_uuid()));
        let repo = base.join("repo");
        let worktree = base.join("wt");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        run_git(&["init"]);
        fs::write(repo.join("README.md"), "hi\n").expect("readme");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);
        run_git(&[
            "worktree",
            "add",
            "--detach",
            worktree.to_str().expect("wt utf8"),
            "HEAD",
        ]);
        let (project, _) = db
            .create_project(&serde_json::json!({
                "name": "wt-commit",
                "path": repo.display().to_string()
            }))
            .expect("create project");
        let canon = fs::canonicalize(&worktree).expect("canon");
        let meta = fs::symlink_metadata(&canon).expect("meta");
        let fp = af_desk_db::worktree_claims::worktree_fingerprint(&canon, &meta).expect("fp");
        let session_id = new_uuid();
        let wt_str = canon.display().to_string();
        let proof = af_desk_db::worktree_claims::CreatedWorktree {
            session_id: session_id.clone(),
            project_id: project.id.clone(),
            path: wt_str.clone(),
            fingerprint: fp,
        };
        let (session, _) = db
            .create_derived_session_with_worktree(
                &serde_json::json!({
                    "id": session_id,
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": wt_str,
                    "worktreePath": wt_str
                }),
                None,
                None,
                af_desk_db::UsageInitiatorKind::Unknown,
                &proof,
            )
            .expect("create session");
        db.set_session_archived(&session.id, true).expect("archive");
        let _claim = db
            .claim_worktree_retirement(&session.id, &wt_str, None)
            .expect("claim")
            .expect("active claim");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let payload = br#"{"message":"late commit"}"#;
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: payload,
        };

        for route in [
            format!("/api/sessions/{}/git/commit", session.id),
            format!("/api/sessions/{}/git/push", session.id),
            format!("/api/sessions/{}/git/status", session.id),
        ] {
            let method = if route.ends_with("/status") {
                Method::GET
            } else {
                Method::POST
            };
            let resp = try_handle_batch3(&method, &route, &ctx)
                .await
                .unwrap_or_else(|| panic!("expected conflict for {method} {route}"));
            assert_eq!(resp.status(), StatusCode::CONFLICT, "{route}");
            let bytes = resp
                .into_body()
                .collect()
                .await
                .expect("collect body")
                .to_bytes();
            let body: Value = serde_json::from_slice(&bytes).expect("json body");
            assert_eq!(body["error"]["code"], "worktree_retiring", "{body}");
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_git_status_output_z_preserves_utf8_spaces_arrows_renames_caps_and_hides_sensitive_untracked()
     {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"## main...origin/main [ahead 3, behind 2]\0");
        raw.extend_from_slice("?? 한글 폴더/파일 -> 이름 .txt\0".as_bytes());
        raw.extend_from_slice(b"??  lead-and-trail \0");
        raw.extend_from_slice(b"R  renamed/new -> path.txt\0old/src.txt\0");
        raw.extend_from_slice(b"?? dir-a/.env\0");
        raw.extend_from_slice(b"?? dir-a/.env.local\0");
        raw.extend_from_slice(b"?? .ssh/id_rsa\0");
        raw.extend_from_slice(b"?? certs/server.pem\0");
        raw.extend_from_slice(b"?? .agent-flow/state.json\0");
        raw.extend_from_slice(b" M tracked.rs\0");

        let (branch, ahead, behind, files, truncated) = super::parse_git_status_output_z(&raw, 100);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(ahead, 3);
        assert_eq!(behind, 2);
        assert!(!truncated);
        let paths: Vec<&str> = files.iter().filter_map(|f| f["path"].as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "한글 폴더/파일 -> 이름 .txt",
                " lead-and-trail ",
                "renamed/new -> path.txt",
                "tracked.rs"
            ]
        );
        assert_eq!(files[2]["status"], "R ");
        assert_eq!(files[2]["origPath"], "old/src.txt");

        let (_, _, _, capped, is_truncated) = super::parse_git_status_output_z(&raw, 2);
        assert_eq!(capped.len(), 2);
        assert!(is_truncated);
    }

    #[tokio::test]
    async fn git_commit_and_push_emit_git_updated_only_on_success() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-git-ev-{}", new_uuid()));
        let repo = base.join("repo");
        let bare = base.join("remote.git");
        fs::create_dir_all(&repo).expect("mkdir repo");
        fs::create_dir_all(&bare).expect("mkdir bare");

        let git_in = |dir: &std::path::Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(dir)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        git_in(&repo, &["init"]);
        git_in(&repo, &["config", "user.name", "Test"]);
        git_in(&repo, &["config", "user.email", "test@example.com"]);
        git_in(&repo, &["config", "commit.gpgsign", "false"]);
        fs::write(repo.join("a.txt"), "v1\n").expect("write v1");
        git_in(&repo, &["add", "a.txt"]);
        git_in(&repo, &["commit", "-m", "init"]);

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "git-ev-proj",
                "path": repo.display().to_string()
            }))
            .expect("create project");
        let (sess, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let call = |path: &str, body: Vec<u8>| {
            let db = Arc::clone(&db);
            let b2 = Arc::clone(&b2);
            let b3 = Arc::clone(&b3);
            let b4 = Arc::clone(&b4);
            let model_discovery = &model_discovery;
            let host_state = &host_state;
            let ingress = &ingress;
            let base = &base;
            let path = path.to_string();
            async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: base,
                    host_state,
                    ingress_mode: ingress,
                    actor: "desktop_owner:local-human",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &body,
                };
                try_handle_batch3(&Method::POST, &path, &ctx)
                    .await
                    .expect("handled")
            }
        };

        let commit_path = format!("/api/sessions/{}/git/commit", sess.id);
        let push_path = format!("/api/sessions/{}/git/push", sess.id);
        let cursor = db.head_seq().expect("head");

        let failed_commit = call(
            &commit_path,
            serde_json::to_vec(&serde_json::json!({ "message": "nothing staged" })).unwrap(),
        )
        .await;
        let failed_commit_status = failed_commit.status();
        let failed_commit_body: Value = serde_json::from_slice(
            &failed_commit
                .into_body()
                .collect()
                .await
                .expect("collect failed_commit")
                .to_bytes(),
        )
        .expect("failed_commit json");
        assert_eq!(
            failed_commit_status,
            StatusCode::CONFLICT,
            "{failed_commit_body}"
        );
        assert_eq!(
            failed_commit_body["error"]["code"], "git_commit_failed",
            "{failed_commit_body}"
        );
        let failed_push = call(
            &push_path,
            serde_json::to_vec(&serde_json::json!({ "remote": "origin" })).unwrap(),
        )
        .await;
        let failed_push_status = failed_push.status();
        let failed_push_body: Value = serde_json::from_slice(
            &failed_push
                .into_body()
                .collect()
                .await
                .expect("collect failed_push")
                .to_bytes(),
        )
        .expect("failed_push json");
        assert_eq!(
            failed_push_status,
            StatusCode::BAD_GATEWAY,
            "{failed_push_body}"
        );
        assert_eq!(
            failed_push_body["error"]["code"], "git_push_failed",
            "{failed_push_body}"
        );
        let head_after_fail = db.head_seq().expect("head");
        assert!(
            db.list_events_in_range(cursor, head_after_fail, 50)
                .expect("events")
                .is_empty()
        );

        fs::write(repo.join("a.txt"), "v2\n").expect("write v2");
        let ok_commit = call(
            &commit_path,
            serde_json::to_vec(&serde_json::json!({ "message": "secret commit note" })).unwrap(),
        )
        .await;
        assert_eq!(ok_commit.status(), StatusCode::OK);

        git_in(&bare, &["init", "--bare"]);
        git_in(&repo, &["remote", "add", "origin", &bare.to_string_lossy()]);
        let branch_name = git_in(&repo, &["symbolic-ref", "--short", "HEAD"])
            .trim()
            .to_string();
        let ok_push = call(
            &push_path,
            serde_json::to_vec(&serde_json::json!({
                "remote": "origin",
                "branch": branch_name
            }))
            .unwrap(),
        )
        .await;
        assert_eq!(ok_push.status(), StatusCode::OK);

        let head_after_ok = db.head_seq().expect("head");
        let events = db
            .list_events_in_range(cursor, head_after_ok, 50)
            .expect("events");
        assert_eq!(events.len(), 2);
        let expected_keys: std::collections::BTreeSet<String> =
            ["projectId", "sessionId", "action", "branch", "commitSha"]
                .into_iter()
                .map(ToString::to_string)
                .collect();
        for (ev, action) in events.iter().zip(["commit", "push"]) {
            assert_eq!(ev.event_type, "git.updated");
            let actual_keys: std::collections::BTreeSet<String> = ev
                .payload
                .as_object()
                .expect("obj")
                .keys()
                .cloned()
                .collect();
            assert_eq!(actual_keys, expected_keys);
            assert_eq!(ev.payload["projectId"], proj.id);
            assert_eq!(ev.payload["sessionId"], sess.id);
            assert_eq!(ev.payload["action"], action);
            assert!(
                ev.payload["commitSha"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            );
            assert!(!ev.payload.to_string().contains("secret commit note"));
        }

        let main_sha = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        git_in(&repo, &["checkout", "-b", "other-branch"]);
        fs::write(repo.join("b.txt"), "other\n").expect("write b");
        git_in(&repo, &["add", "b.txt"]);
        git_in(&repo, &["commit", "-m", "other commit"]);
        let other_sha = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        assert_ne!(main_sha, other_sha);
        git_in(&repo, &["checkout", &branch_name]);

        let cursor_other = db.head_seq().expect("head");
        let push_other = call(
            &push_path,
            serde_json::to_vec(&serde_json::json!({
                "remote": "origin",
                "branch": "other-branch"
            }))
            .unwrap(),
        )
        .await;
        assert_eq!(push_other.status(), StatusCode::OK);
        let push_refspec = call(
            &push_path,
            serde_json::to_vec(&serde_json::json!({
                "remote": "origin",
                "branch": "other-branch:refs/heads/renamed-other"
            }))
            .unwrap(),
        )
        .await;
        assert_eq!(push_refspec.status(), StatusCode::OK);
        let push_delete = call(
            &push_path,
            serde_json::to_vec(&serde_json::json!({
                "remote": "origin",
                "branch": ":refs/heads/renamed-other"
            }))
            .unwrap(),
        )
        .await;
        assert_eq!(push_delete.status(), StatusCode::OK);

        let head_after_other = db.head_seq().expect("head");
        let other_events = db
            .list_events_in_range(cursor_other, head_after_other, 50)
            .expect("other events");
        assert_eq!(other_events.len(), 3);
        assert_eq!(other_events[0].payload["commitSha"], other_sha);
        assert_eq!(other_events[1].payload["commitSha"], other_sha);
        assert_eq!(other_events[2].payload["commitSha"], Value::Null);

        assert_eq!(super::resolve_push_source_ref(None), Some("HEAD"));
        assert_eq!(
            super::resolve_push_source_ref(Some("other-branch")),
            Some("other-branch")
        );
        assert_eq!(
            super::resolve_push_source_ref(Some("+other-branch:refs/heads/dst")),
            Some("other-branch")
        );
        assert_eq!(
            super::resolve_push_source_ref(Some(":refs/heads/dst")),
            None
        );
        assert_eq!(super::resolve_push_source_ref(Some("--delete")), None);
        assert_eq!(super::resolve_push_source_ref(Some("-d")), None);
        assert_eq!(
            super::resolve_push_source_ref(Some("refs/heads/*:refs/heads/*")),
            None
        );
        assert_eq!(super::resolve_push_source_ref(Some("a:b:c")), None);
        assert_eq!(super::resolve_push_source_ref(Some("src:")), None);

        let sanitized = super::sanitize_diagnostic_error("line1\nline2\r\x1b[31merr");
        assert!(!sanitized.chars().any(char::is_control));

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn mobile_default_push_uses_full_branch_ref_when_tag_shares_name() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-git-tag-{}", new_uuid()));
        let repo = base.join("repo");
        let bare = base.join("remote.git");
        fs::create_dir_all(&repo).expect("mkdir repo");
        fs::create_dir_all(&bare).expect("mkdir bare");

        let git_in = |dir: &std::path::Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(dir)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        git_in(&repo, &["init", "-b", "same-name"]);
        git_in(&repo, &["config", "user.name", "Test"]);
        git_in(&repo, &["config", "user.email", "test@example.com"]);
        git_in(&repo, &["config", "commit.gpgsign", "false"]);
        fs::write(repo.join("a.txt"), "tag\n").expect("write tag commit");
        git_in(&repo, &["add", "a.txt"]);
        git_in(&repo, &["commit", "-m", "tag commit"]);
        let tag_sha = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        git_in(&repo, &["tag", "same-name"]);

        fs::write(repo.join("a.txt"), "branch\n").expect("write branch commit");
        git_in(&repo, &["add", "a.txt"]);
        git_in(&repo, &["commit", "-m", "branch commit"]);
        let branch_sha = git_in(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        assert_ne!(tag_sha, branch_sha);

        git_in(&bare, &["init", "--bare"]);
        git_in(&repo, &["remote", "add", "origin", &bare.to_string_lossy()]);

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "git-tag-proj",
                "path": repo.display().to_string()
            }))
            .expect("create project");
        let (sess, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let mobile_token = "cds_test_mobile_tag_collision";
        fs::write(
            base.join("remote-access.json"),
            serde_json::json!({
                "devices": [{
                    "id": "dev-tag-collision",
                    "tokenHash": af_desk_db::write::sha256_lower_hex(mobile_token.as_bytes()),
                    "label": "Phone tag test",
                    "scope": crate::http_primitives::SCOPE_MOBILE_STANDARD,
                    "boundHost": "127.0.0.1:0",
                    "expiresAt": "2099-01-01T00:00:00Z",
                    "projectIds": [proj.id]
                }]
            })
            .to_string(),
        )
        .expect("write remote-access");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        b2.load_mobile_sessions(&base);
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let body = serde_json::to_vec(&serde_json::json!({ "remote": "origin" })).unwrap();
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: crate::http_primitives::SCOPE_MOBILE_STANDARD,
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: Some(mobile_token),
            raw_query: None,
            body: &body,
        };
        let cursor = db.head_seq().expect("head");
        let push_path = format!("/api/sessions/{}/git/push", sess.id);
        let resp = try_handle_batch3(&Method::POST, &push_path, &ctx)
            .await
            .expect("handled");
        assert_eq!(resp.status(), StatusCode::OK);
        let resp_body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(resp_body["branch"], "same-name");

        let head_after = db.head_seq().expect("head");
        let events = db
            .list_events_in_range(cursor, head_after, 50)
            .expect("events");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "git.updated");
        assert_eq!(events[0].payload["branch"], "same-name");
        assert_eq!(events[0].payload["commitSha"], branch_sha);
        assert_ne!(events[0].payload["commitSha"], tag_sha);

        let explicit_body = serde_json::to_vec(&serde_json::json!({
            "remote": "origin",
            "branch": "same-name"
        }))
        .unwrap();
        for (label, actor, bearer) in [
            (
                "mobile",
                crate::http_primitives::SCOPE_MOBILE_STANDARD,
                Some(mobile_token),
            ),
            ("desktop", "desktop_owner:local-human", None),
        ] {
            let push_ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &base,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor,
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: bearer,
                raw_query: None,
                body: &explicit_body,
            };
            let explicit_cursor = db.head_seq().expect("head");
            let explicit_resp = try_handle_batch3(&Method::POST, &push_path, &push_ctx)
                .await
                .expect("handled");
            assert_eq!(explicit_resp.status(), StatusCode::OK, "{label}");
            let explicit_json: Value = serde_json::from_slice(
                &explicit_resp
                    .into_body()
                    .collect()
                    .await
                    .expect("collect")
                    .to_bytes(),
            )
            .expect("json");
            assert_eq!(explicit_json["branch"], "same-name", "{label}");
            let explicit_events = db
                .list_events_in_range(explicit_cursor, db.head_seq().expect("head"), 50)
                .expect("events");
            assert_eq!(explicit_events.len(), 1, "{label}");
            assert_eq!(explicit_events[0].payload["branch"], "same-name", "{label}");
            assert_eq!(
                explicit_events[0].payload["commitSha"], branch_sha,
                "{label}"
            );
            assert_ne!(explicit_events[0].payload["commitSha"], tag_sha, "{label}");
        }

        let (detached_branch, _, _, _, _) =
            super::parse_git_status_output_z(b"## HEAD (no branch)\0", 10);
        assert_eq!(detached_branch, None);

        git_in(&repo, &["checkout", "--detach", "HEAD"]);
        let status_path = format!("/api/sessions/{}/git/status", sess.id);
        let status_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &[],
        };
        let status_resp = try_handle_batch3(&Method::GET, &status_path, &status_ctx)
            .await
            .expect("handled");
        assert_eq!(status_resp.status(), StatusCode::OK);
        let status_json: Value = serde_json::from_slice(
            &status_resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(status_json["branch"], Value::Null, "{status_json}");

        assert_eq!(
            super::normalize_push_refspec("same-name"),
            (
                "refs/heads/same-name:refs/heads/same-name".to_string(),
                "refs/heads/same-name".to_string()
            )
        );
        for passthrough in [
            "heads/same-name",
            "tags/same-name",
            "@",
            "HEAD",
            "refs/heads/same-name",
            "+same-name:refs/heads/same-name",
            "same-name:refs/heads/other",
            "refs/heads/*:refs/heads/*",
        ] {
            assert_eq!(
                super::normalize_push_refspec(passthrough),
                (passthrough.to_string(), passthrough.to_string()),
                "{passthrough}"
            );
        }

        let explicit_head_body =
            serde_json::to_vec(&serde_json::json!({ "remote": "origin", "branch": "HEAD" }))
                .unwrap();
        for (label, actor, bearer) in [
            (
                "mobile",
                crate::http_primitives::SCOPE_MOBILE_STANDARD,
                Some(mobile_token),
            ),
            ("desktop", "desktop_owner:local-human", None),
        ] {
            for (req_label, req_body) in [
                ("default", body.as_slice()),
                ("explicit-head", explicit_head_body.as_slice()),
            ] {
                let push_ctx = Batch3Context {
                    model_discovery: &model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &base,
                    host_state: &host_state,
                    ingress_mode: &ingress,
                    actor,
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: bearer,
                    raw_query: None,
                    body: req_body,
                };
                let detached_push = try_handle_batch3(&Method::POST, &push_path, &push_ctx)
                    .await
                    .expect("handled");
                assert_eq!(
                    detached_push.status(),
                    StatusCode::CONFLICT,
                    "{label}/{req_label}"
                );
                let detached_json: Value = serde_json::from_slice(
                    &detached_push
                        .into_body()
                        .collect()
                        .await
                        .expect("collect")
                        .to_bytes(),
                )
                .expect("json");
                assert_eq!(
                    detached_json["error"]["code"], "detached_head",
                    "{label}/{req_label}"
                );
            }
        }

        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod applied_diff_header_tests {
    use super::applied_diff_file;
    use serde_json::json;

    #[test]
    fn recorded_patches_are_served_as_exactly_one_file_diff() {
        let hunk = "@@ -1 +1 @@\n-a\n+b\n";
        let git = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        let blank = format!("\n{git}");
        let index = format!("Index: x\n===\n{git}");
        let plain = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        let blank_plain = format!("\n{plain}");
        let mail_plain =
            format!("From 0123 Mon Sep 17 00:00:00 2001\nSubject: x\n\n---\n x | 2 +-\n\n{plain}");
        let add_only = "+Call the venue.";
        let del_only = "-first\n--- sql comment\n\\ No newline at end of file\n";
        let mut wrong = Vec::new();
        for (action, path, patch, expected, counts) in [
            (
                "edit",
                "src/a.rs",
                Some(hunk),
                format!("diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n{hunk}"),
                None,
            ),
            (
                "add",
                "empty.txt",
                None,
                "diff --git a/empty.txt b/empty.txt\n--- /dev/null\n+++ b/empty.txt".to_string(),
                None,
            ),
            (
                "delete",
                "old.txt",
                Some("@@ -1 +0,0 @@\n-a\n"),
                "diff --git a/old.txt b/old.txt\n--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n"
                    .to_string(),
                None,
            ),
            (
                "rename",
                "my dir/\"q\".txt",
                Some(""),
                "diff --git a/my dir/\"q\".txt b/my dir/\"q\".txt\n--- a/my dir/\"q\".txt\n+++ b/my dir/\"q\".txt"
                    .to_string(),
                None,
            ),
            (
                "edit",
                "x.png",
                Some("Binary files a/x.png and b/x.png differ\n"),
                "diff --git a/x.png b/x.png\n--- a/x.png\n+++ b/x.png\nBinary files a/x.png and b/x.png differ\n"
                    .to_string(),
                None,
            ),
            ("edit", "x", Some(git), git.to_string(), None),
            ("edit", "x", Some(plain), git.to_string(), None),
            ("edit", "x", Some(&blank), blank.clone(), None),
            ("edit", "x", Some(&index), index.clone(), None),
            ("edit", "x", Some(&blank_plain), git.to_string(), None),
            ("edit", "x", Some(&mail_plain), git.to_string(), None),
            (
                "add",
                "notes.txt",
                Some(add_only),
                "diff --git a/notes.txt b/notes.txt\n--- /dev/null\n+++ b/notes.txt\n@@ -0,0 +1,1 @@\n+Call the venue."
                    .to_string(),
                Some((1usize, 0usize)),
            ),
            (
                "delete",
                "q.sql",
                Some(del_only),
                "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-first\n--- sql comment\n\\ No newline at end of file\n"
                    .to_string(),
                Some((0usize, 2usize)),
            ),
        ] {
            let mut record = json!({"path": path, "action": action, "state": "applied"});
            if let Some(patch) = patch {
                record["patch"] = json!(patch);
            }
            let file = applied_diff_file(&record).expect("applied record");
            if file["patch"] != expected {
                wrong.push((patch.map(str::to_owned), file["patch"].clone()));
            }
            if let Some((additions, deletions)) = counts {
                assert_eq!(file["additions"], json!(additions), "{path}");
                assert_eq!(file["deletions"], json!(deletions), "{path}");
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}

#[cfg(test)]
mod workbench_conflict_commit_tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use af_desk_db::DeskDb;
    use af_desk_db::write::new_uuid;
    use http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use super::{
        CONFLICT_BINARY_PROBE_BYTES, ConflictStreamScanner, MAX_COMPARE_DIFF_BYTES,
        MAX_UNTRACKED_DIFF_FILE_BYTES, MAX_UNTRACKED_DIFF_FILES,
        find_unmerged_paths_with_unsafe_attrs, git_subcommand_label, parse_numstat_files_z,
        parse_unsafe_attrs_z, run_git_with_timeout, scan_worktree_regular_file,
        split_unified_diff_by_file,
    };

    fn bytes_have_conflict_markers(bytes: &[u8]) -> bool {
        let mut scanner = ConflictStreamScanner::new();
        scanner.push(bytes);
        scanner.finish().has_conflict_markers
    }
    use crate::auth::IngressMode;
    use crate::batch2_state::Batch2State;
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3};
    use crate::routes_wave0::HostRuntimeState;

    struct TempRepo {
        base: PathBuf,
        repo: PathBuf,
    }

    impl TempRepo {
        fn new(prefix: &str) -> Self {
            let base = std::env::temp_dir().join(format!("af-{prefix}-{}", new_uuid()));
            let repo = base.join("repo");
            fs::create_dir_all(&repo).expect("mkdir repo");
            let this = Self { base, repo };
            this.git_ok(&["init", "-b", "main"]);
            this.git_ok(&["config", "user.name", "Test"]);
            this.git_ok(&["config", "user.email", "test@example.com"]);
            this.git_ok(&["config", "commit.gpgsign", "false"]);
            this.git_ok(&["config", "core.hooksPath", "/dev/null"]);
            fs::write(this.repo.join("base.txt"), "base\n").expect("write base");
            this.git_ok(&["add", "base.txt"]);
            this.git_ok(&["commit", "-m", "init"]);
            this
        }

        fn git_raw(&self, args: &[&str]) -> std::process::Output {
            crate::git_env::git_std_command()
                .arg("-C")
                .arg(&self.repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("run git")
        }

        fn git_ok(&self, args: &[&str]) -> String {
            let out = self.git_raw(args);
            assert!(
                out.status.success(),
                "git {args:?} failed: stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        fn commit_count(&self) -> u64 {
            self.git_ok(&["rev-list", "--count", "HEAD"])
                .parse()
                .expect("commit count")
        }

        fn unmerged_output(&self) -> String {
            self.git_ok(&["ls-files", "-u"])
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    struct TestHarness {
        db: Arc<DeskDb>,
        model_discovery: ModelDiscoveryCache,
        b2: Arc<Batch2State>,
        b3: Arc<Batch3State>,
        b4: Arc<Batch4State>,
        host_state: HostRuntimeState,
        ingress: IngressMode,
        data_dir: PathBuf,
        session_id: String,
    }

    impl TestHarness {
        fn for_repo(repo: &Path, data_dir: &Path) -> Self {
            let migrations = af_desk_db::test_support::migrations_dir();
            let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
            let repo_str = repo.display().to_string();
            let (project, _) = db
                .create_project(&json!({
                    "name": "conflict-test",
                    "path": repo_str
                }))
                .expect("create project");
            let session_id = new_uuid();
            db.create_session(
                &json!({
                    "id": session_id,
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": repo_str,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
            Self {
                db,
                model_discovery: ModelDiscoveryCache::new(None),
                b2: Arc::new(Batch2State::default()),
                b3: Arc::new(Batch3State::default()),
                b4: Arc::new(Batch4State::default()),
                host_state: HostRuntimeState::new(HostMode::Normal),
                ingress: IngressMode::Local,
                data_dir: data_dir.to_path_buf(),
                session_id,
            }
        }

        async fn post_commit(&self, payload: Value) -> (StatusCode, Value) {
            let bytes = serde_json::to_vec(&payload).expect("serialize payload");
            let ctx = Batch3Context {
                model_discovery: &self.model_discovery,
                db: &self.db,
                b2: &self.b2,
                state: &self.b3,
                realtime: &self.b4,
                data_dir: &self.data_dir,
                host_state: &self.host_state,
                ingress_mode: &self.ingress,
                actor: "desktop_owner:local-human",
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: None,
                raw_query: None,
                body: &bytes,
            };
            let route = format!("/api/sessions/{}/git/commit", self.session_id);
            let resp = try_handle_batch3(&Method::POST, &route, &ctx)
                .await
                .expect("commit route handled");
            let status = resp.status();
            let body_bytes = resp
                .into_body()
                .collect()
                .await
                .expect("collect body")
                .to_bytes();
            let body: Value = serde_json::from_slice(&body_bytes).expect("json body");
            (status, body)
        }
    }

    #[test]
    fn git_subcommand_label_skips_global_flags_and_their_values() {
        assert_eq!(git_subcommand_label(&["commit", "-m", "msg"]), "commit");
        assert_eq!(
            git_subcommand_label(&["-c", "core.hooksPath=/tmp/h", "commit", "-m", "msg"]),
            "commit"
        );
        assert_eq!(
            git_subcommand_label(&["-C", "/tmp/repo", "--literal-pathspecs", "add", "--", "a"]),
            "add"
        );
        assert_eq!(
            git_subcommand_label(&["--git-dir", "/tmp/g", "--work-tree", "/tmp/w", "status"]),
            "status"
        );
        assert_eq!(git_subcommand_label(&["-c", "a=b", "--"]), "command");
    }

    #[test]
    fn conflict_marker_scanner_detects_real_blocks_and_ignores_markdown_and_binary() {
        assert!(bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n"
        ));
        assert!(bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n||||||| base\nancestor\n=======\ntheirs\n>>>>>>> branch\n"
        ));
        assert!(bytes_have_conflict_markers(
            b"<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> branch"
        ));
        assert!(!bytes_have_conflict_markers(
            b"Heading\n=======\n\nBody text\n"
        ));
        assert!(!bytes_have_conflict_markers(b"<<<<<<< HEAD\nonly start\n"));
        assert!(!bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n\0binary"
        ));
    }

    #[test]
    fn conflict_stream_scanner_handles_chunk_boundaries_long_lines_and_nul_probe() {
        let block = b"<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> branch\r";
        let mut scanner = ConflictStreamScanner::new();
        for b in block {
            scanner.push(std::slice::from_ref(b));
        }
        let res = scanner.finish();
        assert!(!res.is_binary);
        assert!(res.has_conflict_markers);

        let mut split_nul = ConflictStreamScanner::new();
        split_nul.push(b"<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n");
        assert!(!split_nul.can_stop_early());
        split_nul.push(b"padding");
        split_nul.push(b"\0tail");
        assert!(split_nul.can_stop_early());
        let res = split_nul.finish();
        assert!(res.is_binary);
        assert!(!res.has_conflict_markers);

        let mut edge_binary = vec![b'a'; CONFLICT_BINARY_PROBE_BYTES - 1];
        edge_binary.push(0);
        edge_binary.extend_from_slice(b"\n<<<<<<< HEAD\n=======\n>>>>>>> branch\n");
        let mut s = ConflictStreamScanner::new();
        s.push(&edge_binary[..100]);
        s.push(&edge_binary[100..]);
        let res = s.finish();
        assert!(res.is_binary);
        assert!(!res.has_conflict_markers);

        let mut late_nul = vec![b'a'; CONFLICT_BINARY_PROBE_BYTES];
        late_nul.push(0);
        late_nul.extend_from_slice(b"\n<<<<<<< HEAD\n=======\n>>>>>>> branch\n");
        let mut s = ConflictStreamScanner::new();
        s.push(&late_nul[..CONFLICT_BINARY_PROBE_BYTES - 10]);
        s.push(&late_nul[CONFLICT_BINARY_PROBE_BYTES - 10..]);
        let res = s.finish();
        assert!(!res.is_binary);
        assert!(res.has_conflict_markers);

        let mut early_stop = Vec::from(&b"<<<<<<< HEAD\n=======\n>>>>>>> branch\n"[..]);
        early_stop.resize(CONFLICT_BINARY_PROBE_BYTES, b'x');
        let mut s = ConflictStreamScanner::new();
        s.push(&early_stop);
        assert!(s.can_stop_early());
        s.push(b"\0after-probe-window");
        let res = s.finish();
        assert!(!res.is_binary);
        assert!(res.has_conflict_markers);

        let mut long_block = b"<<<<<<< ".to_vec();
        long_block.extend(std::iter::repeat_n(b'h', 12_000));
        long_block.extend_from_slice(b"\n=======\n>>>>>>> ");
        long_block.extend(std::iter::repeat_n(b'b', 12_000));
        long_block.push(b'\n');
        assert!(bytes_have_conflict_markers(&long_block));

        assert!(!bytes_have_conflict_markers(
            b"<<<<<<<\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> branch\n"
        ));
        assert!(!bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n======= \ntheirs\n>>>>>>> branch\n"
        ));
        assert!(!bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n=======\r\r\ntheirs\n>>>>>>> branch\n"
        ));
        assert!(!bytes_have_conflict_markers(
            b"<<<<<<< HEAD\nours\n=======\rx\ntheirs\n>>>>>>> branch\n"
        ));

        let tr = TempRepo::new("wb-stream-scan");
        let file_path = tr.repo.join("stream.txt");
        let mut content = vec![b'a'; 10_000];
        content.push(b'\n');
        content.extend_from_slice(b"<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> side\n");
        fs::write(&file_path, content).expect("write stream file");
        let scan = scan_worktree_regular_file(&tr.repo, "stream.txt").expect("scan file");
        assert!(!scan.is_binary);
        assert!(scan.has_conflict_markers);

        let bin_path = tr.repo.join("stream.bin");
        let mut bin_content = b"<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> side\n".to_vec();
        bin_content.push(0);
        bin_content.resize(20_000, b'z');
        fs::write(&bin_path, bin_content).expect("write bin file");
        let scan = scan_worktree_regular_file(&tr.repo, "stream.bin").expect("scan bin");
        assert!(scan.is_binary);
        assert!(!scan.has_conflict_markers);
    }

    #[test]
    fn parse_unsafe_attrs_z_handles_merge_values_empty_attr_and_malformed_output() {
        assert!(
            parse_unsafe_attrs_z(b"", true, true)
                .expect("empty")
                .is_empty()
        );

        let raw = concat!(
            "unspec.txt\0merge\0unspecified\0",
            "set.txt\0merge\0set\0",
            "text.txt\0merge\0text\0",
            "unset.txt\0merge\0unset\0",
            "bin_driver.txt\0merge\0binary\0",
            "empty.txt\0merge\0\0",
            "union.txt\0merge\0union\0",
            "bin_attr.txt\0binary\0set\0",
            "nobin_attr.txt\0binary\0unset\0",
            "marker7.txt\0conflict-marker-size\07\0",
            "marker20.txt\0conflict-marker-size\020\0",
            "marker_empty.txt\0conflict-marker-size\0\0",
        )
        .as_bytes();

        let safe_default = parse_unsafe_attrs_z(raw, true, true).expect("safe default");
        let expected_safe: std::collections::BTreeSet<String> = [
            "unset.txt",
            "bin_driver.txt",
            "empty.txt",
            "union.txt",
            "bin_attr.txt",
            "marker20.txt",
            "marker_empty.txt",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(safe_default, expected_safe);

        let unsafe_default = parse_unsafe_attrs_z(raw, false, true).expect("unsafe default");
        let mut expected_unsafe = expected_safe.clone();
        expected_unsafe.insert("unspec.txt".to_string());
        assert_eq!(unsafe_default, expected_unsafe);

        let unsafe_text_driver =
            parse_unsafe_attrs_z(raw, true, false).expect("unsafe text driver");
        let mut expected_text_driver = expected_safe;
        expected_text_driver.insert("text.txt".to_string());
        assert_eq!(unsafe_text_driver, expected_text_driver);

        assert!(parse_unsafe_attrs_z(b"a.txt\0merge\0set", true, true).is_err());
        assert!(parse_unsafe_attrs_z(b"a.txt\0merge\0", true, true).is_err());
        assert!(parse_unsafe_attrs_z(b"\0merge\0set\0", true, true).is_err());
        assert!(parse_unsafe_attrs_z(b"a.txt\0\0set\0", true, true).is_err());
        assert!(parse_unsafe_attrs_z(b"\0", true, true).is_err());
    }

    #[tokio::test]
    async fn find_unmerged_paths_with_unsafe_attrs_respects_merge_default_binary() {
        let tr = TempRepo::new("wb-merge-default-bin");
        tr.git_ok(&["config", "merge.default", "binary"]);
        fs::write(
            tr.repo.join(".gitattributes"),
            "set.txt merge\ntext.txt merge=text\nunset.txt -merge\nbindrv.txt merge=binary\nempty.txt merge=\n",
        )
        .expect("write gitattributes");
        let paths: Vec<String> = [
            "set.txt",
            "text.txt",
            "unset.txt",
            "bindrv.txt",
            "empty.txt",
            "unspec.txt",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let flagged = find_unmerged_paths_with_unsafe_attrs(&tr.repo, &paths)
            .await
            .expect("check attrs");
        let expected: std::collections::BTreeSet<String> =
            ["unset.txt", "bindrv.txt", "empty.txt", "unspec.txt"]
                .into_iter()
                .map(String::from)
                .collect();
        assert_eq!(flagged, expected);

        tr.git_ok(&["config", "merge.default", "text"]);
        let flagged_text_default = find_unmerged_paths_with_unsafe_attrs(&tr.repo, &paths)
            .await
            .expect("check attrs with text default");
        let expected_text_default: std::collections::BTreeSet<String> =
            ["unset.txt", "bindrv.txt", "empty.txt"]
                .into_iter()
                .map(String::from)
                .collect();
        assert_eq!(flagged_text_default, expected_text_default);

        tr.git_ok(&["config", "merge.text.driver", "false"]);
        let flagged_custom_driver = find_unmerged_paths_with_unsafe_attrs(&tr.repo, &paths)
            .await
            .expect("check attrs with custom merge.text.driver");
        let expected_custom_driver: std::collections::BTreeSet<String> = [
            "text.txt",
            "unset.txt",
            "bindrv.txt",
            "empty.txt",
            "unspec.txt",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(flagged_custom_driver, expected_custom_driver);
    }

    #[tokio::test]
    async fn workbench_git_commit_rejects_conflict_markers_and_preserves_index() {
        let tr = TempRepo::new("wb-conflict-markers");
        let harness = TestHarness::for_repo(&tr.repo, &tr.base);
        let before_count = tr.commit_count();

        let conflict_content = "<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> side\n";
        fs::write(tr.repo.join("conflict.txt"), conflict_content).expect("write conflict");
        tr.git_ok(&["add", "conflict.txt"]);

        let (st, body) = harness
            .post_commit(json!({ "message": "bad staged", "stageAll": false }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);

        let (st, body) = harness
            .post_commit(json!({ "message": "bad stage all", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);

        tr.git_ok(&["reset", "HEAD", "conflict.txt"]);
        fs::write(tr.repo.join("clean.txt"), "ok\n").expect("write clean");
        tr.git_ok(&["add", "clean.txt"]);

        let (st, body) = harness
            .post_commit(json!({ "message": "has untracked conflict", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);
        let staged = tr.git_ok(&["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "clean.txt");
    }

    #[tokio::test]
    async fn workbench_git_commit_rejects_unmerged_index_and_allows_resolved_merge() {
        let tr = TempRepo::new("wb-unmerged-merge");
        let harness = TestHarness::for_repo(&tr.repo, &tr.base);

        tr.git_ok(&["checkout", "-b", "side"]);
        fs::write(tr.repo.join("base.txt"), "side change\n").expect("write side");
        tr.git_ok(&["commit", "-am", "side"]);
        let side_sha = tr.git_ok(&["rev-parse", "HEAD"]);
        tr.git_ok(&["checkout", "main"]);
        fs::write(tr.repo.join("base.txt"), "main change\n").expect("write main");
        tr.git_ok(&["commit", "-am", "main"]);

        let merge_out = tr.git_raw(&["merge", "--no-commit", "side"]);
        assert!(!merge_out.status.success(), "expected merge conflict");
        assert!(!tr.unmerged_output().is_empty());
        let before_count = tr.commit_count();

        let (st, body) = harness
            .post_commit(json!({ "message": "commit during conflict", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);
        assert!(
            !tr.unmerged_output().is_empty(),
            "unmerged index entries must remain untouched"
        );

        fs::write(tr.repo.join("base.txt"), "resolved merge\n").expect("write resolved");
        assert!(tr.repo.join(".git/MERGE_HEAD").exists());
        assert!(!tr.unmerged_output().is_empty());

        let (st, body) = harness
            .post_commit(json!({ "message": "resolved merge", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true, "{body}");
        assert!(tr.unmerged_output().is_empty());
        assert_eq!(tr.git_ok(&["rev-parse", "HEAD^2"]), side_sha);
        assert_eq!(
            tr.git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
                .parse::<u64>()
                .expect("first-parent count"),
            before_count + 1
        );
    }

    #[tokio::test]
    async fn workbench_git_commit_rejects_modify_delete_and_binary_unmerged_conflicts() {
        let tr = TempRepo::new("wb-mod-del-bin");
        let harness = TestHarness::for_repo(&tr.repo, &tr.base);
        fs::write(tr.repo.join("victim.txt"), "orig\n").expect("write victim");
        fs::write(tr.repo.join("blob.bin"), b"seed\0\x01\x02").expect("write bin");
        tr.git_ok(&["add", "."]);
        tr.git_ok(&["commit", "-m", "seed files"]);

        tr.git_ok(&["checkout", "-b", "side"]);
        tr.git_ok(&["rm", "victim.txt"]);
        fs::write(tr.repo.join("blob.bin"), b"side\0\x03\x04").expect("write bin side");
        tr.git_ok(&["add", "-A"]);
        tr.git_ok(&["commit", "-m", "side changes"]);

        tr.git_ok(&["checkout", "main"]);
        fs::write(tr.repo.join("victim.txt"), "modified on main\n").expect("modify victim");
        fs::write(tr.repo.join("blob.bin"), b"main\0\x05\x06").expect("write bin main");
        tr.git_ok(&["add", "-A"]);
        tr.git_ok(&["commit", "-m", "main changes"]);

        let merge_out = tr.git_raw(&["merge", "--no-commit", "side"]);
        assert!(!merge_out.status.success(), "expected merge conflict");
        let before_count = tr.commit_count();

        let (st, body) = harness
            .post_commit(json!({ "message": "try stageAll", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);
        assert!(!tr.unmerged_output().is_empty());

        let (st, body) = harness
            .post_commit(json!({ "message": "try victim only", "paths": ["victim.txt"] }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");

        let (st, body) = harness
            .post_commit(json!({ "message": "try binary only", "paths": ["blob.bin"] }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
    }

    #[tokio::test]
    async fn workbench_git_commit_handles_subdir_cwd_dot_prefix_colon_dash_and_deleted_staged() {
        let tr = TempRepo::new("wb-edge-paths");
        let sub = tr.repo.join("sub");
        fs::create_dir_all(&sub).expect("mkdir sub");
        let harness = TestHarness::for_repo(&sub, &tr.base);
        let conflict_content = "<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> side\n";

        fs::write(tr.repo.join("root-conflict.txt"), conflict_content).expect("write root");
        tr.git_ok(&["add", "root-conflict.txt"]);
        let before_count = tr.commit_count();

        let (st, body) = harness
            .post_commit(json!({ "message": "subdir bypass", "stageAll": false }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);

        fs::remove_file(tr.repo.join("root-conflict.txt")).expect("rm root conflict");
        let (st, body) = harness
            .post_commit(json!({ "message": "deleted staged conflict", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_commit_failed", "{body}");

        fs::write(sub.join("conflict.txt"), conflict_content).expect("write sub conflict");
        let (st, body) = harness
            .post_commit(json!({ "message": "dot prefix", "paths": ["./conflict.txt"] }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");

        fs::remove_file(sub.join("conflict.txt")).expect("rm sub conflict");
        fs::write(tr.repo.join("0:colon.txt"), conflict_content).expect("write colon");
        tr.git_ok(&["add", "0:colon.txt"]);
        let (st, body) = harness
            .post_commit(json!({ "message": "colon staged", "stageAll": false }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        tr.git_ok(&["rm", "--cached", "0:colon.txt"]);
        fs::remove_file(tr.repo.join("0:colon.txt")).expect("rm colon");

        fs::write(sub.join("-conflict.txt"), conflict_content).expect("write dash");
        let (st, body) = harness
            .post_commit(json!({ "message": "dash untracked", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "git_unresolved_conflict", "{body}");
        assert_eq!(tr.commit_count(), before_count);
    }

    #[tokio::test]
    async fn workbench_git_commit_allows_deleting_previously_staged_conflict_file() {
        let tr = TempRepo::new("wb-rm-staged-conflict");
        let harness = TestHarness::for_repo(&tr.repo, &tr.base);
        let conflict_content = "<<<<<<< HEAD\nleft\n=======\nright\n>>>>>>> side\n";
        fs::write(tr.repo.join("drop-me.txt"), conflict_content).expect("write drop-me");
        tr.git_ok(&["add", "drop-me.txt"]);
        fs::write(tr.repo.join("keep.txt"), "clean\n").expect("write keep");
        tr.git_ok(&["add", "keep.txt"]);
        fs::remove_file(tr.repo.join("drop-me.txt")).expect("rm drop-me");
        let before_count = tr.commit_count();

        let (st, body) = harness
            .post_commit(json!({ "message": "drop conflict", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(tr.commit_count(), before_count + 1);
    }

    #[tokio::test]
    async fn workbench_git_commit_allows_markdown_setext_heading_underline() {
        let tr = TempRepo::new("wb-md-underline");
        let harness = TestHarness::for_repo(&tr.repo, &tr.base);
        let before_count = tr.commit_count();

        fs::write(
            tr.repo.join("README.md"),
            "Project Title\n=======\n\nNormal documentation line.\n",
        )
        .expect("write markdown");

        let (st, body) = harness
            .post_commit(json!({ "message": "add readme", "stageAll": true }))
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(tr.commit_count(), before_count + 1);
    }

    #[tokio::test]
    async fn workbench_git_commit_rejects_unmarked_unmerged_binary_and_gitattribute_conflicts() {
        let cases = [
            (
                "text_vs_bin",
                None,
                "data.dat",
                b"text\n".as_slice(),
                b"bin\0\x01\x02".as_slice(),
            ),
            (
                "attr_nomerge",
                Some("*.lock -merge\n"),
                "app.lock",
                b"ours\n".as_slice(),
                b"theirs\n".as_slice(),
            ),
            (
                "attr_binary",
                Some("*.lock binary\n"),
                "app.lock",
                b"ours\n".as_slice(),
                b"theirs\n".as_slice(),
            ),
            (
                "attr_marker_size_20",
                Some("* conflict-marker-size=20\n"),
                "note.txt",
                b"ours\n".as_slice(),
                b"theirs\n".as_slice(),
            ),
        ];

        for (label, gitattributes, filename, main_bytes, side_bytes) in cases {
            let tr = TempRepo::new(&format!("wb-unmarked-{label}"));
            let harness = TestHarness::for_repo(&tr.repo, &tr.base);
            if let Some(attrs) = gitattributes {
                fs::write(tr.repo.join(".gitattributes"), attrs).expect("write gitattributes");
            }
            fs::write(tr.repo.join(filename), b"seed\n").expect("write seed");
            tr.git_ok(&["add", "."]);
            tr.git_ok(&["commit", "-m", "seed"]);

            tr.git_ok(&["checkout", "-b", "side"]);
            fs::write(tr.repo.join(filename), side_bytes).expect("write side");
            tr.git_ok(&["add", filename]);
            tr.git_ok(&["commit", "-m", "side"]);

            tr.git_ok(&["checkout", "main"]);
            fs::write(tr.repo.join(filename), main_bytes).expect("write main");
            tr.git_ok(&["add", filename]);
            tr.git_ok(&["commit", "-m", "main"]);

            let merge_out = tr.git_raw(&["merge", "--no-commit", "side"]);
            assert!(!merge_out.status.success(), "{label}: expected conflict");
            assert!(
                !tr.unmerged_output().is_empty(),
                "{label}: expected unmerged"
            );
            let before_count = tr.commit_count();

            let (st, body) = harness
                .post_commit(json!({ "message": "try commit", "stageAll": true }))
                .await;
            assert_eq!(st, StatusCode::CONFLICT, "{label}: {body}");
            assert_eq!(
                body["error"]["code"], "git_unresolved_conflict",
                "{label}: {body}"
            );
            assert_eq!(tr.commit_count(), before_count, "{label}");
            assert!(
                !tr.unmerged_output().is_empty(),
                "{label}: index must stay unmerged"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_git_with_timeout_returns_timeout_error_for_slow_command() {
        use std::os::unix::fs::PermissionsExt;

        let tr = TempRepo::new("wb-git-timeout");
        let hooks_dir = tr.base.join("hooks");
        fs::create_dir_all(&hooks_dir).expect("mkdir hooks");
        let pid_file = tr.base.join("hook.pid");
        let hook_path = hooks_dir.join("pre-commit");
        let script = format!(
            "#!/bin/sh\necho $$ > \"{}\"\nexec sleep 5\n",
            pid_file.display()
        );
        fs::write(&hook_path, script).expect("write hook");
        let mut perms = fs::metadata(&hook_path).expect("hook meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&hook_path, perms).expect("chmod hook");

        fs::write(tr.repo.join("note.txt"), "hello\n").expect("write note");
        tr.git_ok(&["add", "note.txt"]);

        let hooks_cfg = format!("core.hooksPath={}", hooks_dir.display());
        let start = Instant::now();
        let err = run_git_with_timeout(
            &tr.repo,
            &["-c", &hooks_cfg, "commit", "-m", "slow"],
            false,
            Duration::from_millis(200),
        )
        .await
        .expect_err("expected timeout");
        let elapsed = start.elapsed();

        #[cfg(unix)]
        if let Ok(raw_pid) = fs::read_to_string(&pid_file) {
            let pid = raw_pid.trim();
            if let Ok(parsed) = pid.parse::<u32>() {
                let alive = crate::process_group::is_process_group_alive(parsed);
                if alive {
                    let _ = std::process::Command::new("kill")
                        .args(["-9", pid])
                        .output();
                }
                assert!(!alive, "timed out hook process {pid} should be reaped");
            }
        }

        assert!(err.contains("git commit timed out"), "{err}");
        assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    }

    #[test]
    fn split_and_numstat_strip_only_trailing_tab_on_spaced_diff_headers() {
        let diff_text = concat!(
            "diff --git a/회의 기록.md b/회의 기록.md\n",
            "index 1111111..2222222 100644\n",
            "--- a/회의 기록.md\t\n",
            "+++ b/회의 기록.md\t\n",
            "@@ -1 +1,2 @@\n",
            " 기존\n",
            "+회의 추가\n",
            "diff --git a/회의 폴더/표.md b/회의 폴더/표.md\n",
            "index 1111111..3333333 100644\n",
            "--- a/회의 폴더/표.md\t\n",
            "+++ b/회의 폴더/표.md\t\n",
            "@@ -1 +1,2 @@\n",
            " 표\n",
            "+항목 추가\n",
            "diff --git a/sp ace.md b/sp ace.md\n",
            "index 1111111..4444444 100644\n",
            "--- a/sp ace.md\t\n",
            "+++ b/sp ace.md\t\n",
            "@@ -1 +1,2 @@\n",
            " a\n",
            "+b\n",
            "diff --git a/trailing  b/trailing \n",
            "index 1111111..5555555 100644\n",
            "--- a/trailing \t\n",
            "+++ b/trailing \t\n",
            "@@ -1 +1,2 @@\n",
            " t\n",
            "+u\n",
            "diff --git header-without-b-prefix\n",
            "deleted file mode 100644\n",
            "index 1111111..0000000\n",
            "--- a/del me.md\t\n",
            "+++ /dev/null\n",
            "@@ -1 +0,0 @@\n",
            "-gone\n",
        );
        let chunks = split_unified_diff_by_file(diff_text);
        let paths: Vec<&str> = chunks.iter().map(|(p, _, _)| p.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "회의 기록.md",
                "회의 폴더/표.md",
                "sp ace.md",
                "trailing ",
                "del me.md",
            ]
        );
        let numstat = concat!(
            "1\t0\t회의 기록.md\0",
            "1\t0\t회의 폴더/표.md\0",
            "1\t0\tsp ace.md\0",
            "1\t0\ttrailing \0",
            "0\t1\tdel me.md\0",
        );
        let files = parse_numstat_files_z(numstat.as_bytes(), diff_text);
        assert_eq!(files.len(), 5, "{files:?}");
        for (expected_path, expected_change, needle) in [
            ("회의 기록.md", "modify", "+회의 추가"),
            ("회의 폴더/표.md", "modify", "+항목 추가"),
            ("sp ace.md", "modify", "+b"),
            ("trailing ", "modify", "+u"),
            ("del me.md", "delete", "-gone"),
        ] {
            let entry = files
                .iter()
                .find(|f| f["path"] == expected_path)
                .unwrap_or_else(|| panic!("missing {expected_path}: {files:?}"));
            assert_eq!(entry["change"], expected_change, "{entry}");
            let patch = entry["patch"].as_str().unwrap_or_default();
            assert!(patch.contains(needle), "{expected_path}: {patch}");
        }
    }

    #[tokio::test]
    async fn compare_diff_uses_other_session_checkpoint_and_enforces_project_scope() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-compare-{}", new_uuid()));
        let repo = base.join("repo-a");
        let repo_b = base.join("repo-b");
        fs::create_dir_all(&repo).expect("mkdir repo-a");
        fs::create_dir_all(&repo_b).expect("mkdir repo-b");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(repo.join("file.txt"), "from-s1\n").expect("write s1");
        run_git(&["add", "file.txt"]);
        run_git(&["commit", "-m", "s1"]);
        let sha_s1 = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["update-ref", "refs/codeden/checkpoints/s1/0", &sha_s1]);
        fs::write(repo.join("file.txt"), "base\n").expect("write base");
        run_git(&["add", "file.txt"]);
        run_git(&["commit", "-m", "base"]);
        fs::write(repo.join("file.txt"), "from-s2\n").expect("write s2");

        let (proj_a, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-a",
                "path": repo.display().to_string()
            }))
            .expect("create proj-a");
        let (proj_b, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-b",
                "path": repo_b.display().to_string()
            }))
            .expect("create proj-b");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        let (s_other, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_b.id,
                    "role": "agent",
                    "cwd": repo_b.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_other");
        let cp_at = "2026-12-25T00:00:00Z";
        db.insert_session_checkpoint(
            &s1.id,
            0,
            "refs/codeden/checkpoints/s1/0",
            &sha_s1,
            None,
            cp_at,
        )
        .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", s2.id);

        let payload_ok = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx_ok = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload_ok,
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_ok)
            .await
            .expect("compare response");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["scope"],
            serde_json::json!({ "kind": "compare", "sessionId": s1.id })
        );
        assert_eq!(
            body["against"],
            serde_json::json!({ "sessionId": s1.id, "index": 0, "at": cp_at })
        );
        let diff_text = body["diff"].as_str().expect("diff string");
        assert!(diff_text.contains("-from-s1"), "{diff_text}");
        assert!(diff_text.contains("+from-s2"), "{diff_text}");
        assert!(!diff_text.contains("-base"), "{diff_text}");

        let payload_other = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_other.id
        }))
        .expect("json");
        let ctx_other = Batch3Context {
            body: &payload_other,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_other)
            .await
            .expect("cross project response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "different_project", "{body}");

        let restricted_scope =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![proj_a.id.clone()]));
        let resp = crate::mobile_project_guard::with_request_scope(
            restricted_scope,
            try_handle_batch3(&Method::POST, &route, &ctx_other),
        )
        .await
        .expect("scoped response");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "session_not_found", "{body}");

        let (s_no_cp, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_no_cp");
        let payload_no_cp = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_no_cp.id
        }))
        .expect("json");
        let ctx_no_cp = Batch3Context {
            body: &payload_no_cp,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_no_cp)
            .await
            .expect("no checkpoints response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "no_checkpoints", "{body}");

        let (s_diff_runner, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_diff_runner");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET runner_id = 'other-runner' WHERE id = ?1",
                [&s_diff_runner.id],
            )?;
            Ok(())
        })
        .expect("update runner_id");
        let payload_diff_runner = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s_diff_runner.id
        }))
        .expect("json");
        let ctx_diff_runner = Batch3Context {
            body: &payload_diff_runner,
            ..ctx_ok
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_diff_runner)
            .await
            .expect("different runner response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "different_runner", "{body}");

        let sha_base = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["update-ref", "refs/codeden/checkpoints/s1/0", &sha_base]);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_ok)
            .await
            .expect("ref mismatch response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "checkpoint_ref_mismatch", "{body}");

        fs::write(repo.join("shared.txt"), "same-untracked\n").expect("write shared");
        let cp_tree = crate::git_checkpoint::snapshot_tree(&repo, &s1.id)
            .await
            .expect("snapshot cp tree");
        let sha_cp_untracked = run_git(&["commit-tree", &cp_tree, "-m", "cp-with-untracked"])
            .trim()
            .to_string();
        run_git(&[
            "update-ref",
            "refs/codeden/checkpoints/s1/1",
            &sha_cp_untracked,
        ]);
        db.insert_session_checkpoint(
            &s1.id,
            1,
            "refs/codeden/checkpoints/s1/1",
            &sha_cp_untracked,
            None,
            "2026-12-25T00:01:00Z",
        )
        .expect("insert cp 1");
        fs::write(repo.join("new_only.txt"), "hello-new\n").expect("write new_only");
        let resp = try_handle_batch3(&Method::POST, &route, &ctx_ok)
            .await
            .expect("compare untracked response");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        let diff_text = body["diff"].as_str().expect("diff string");
        assert!(diff_text.contains("+hello-new"), "{diff_text}");
        assert!(!diff_text.contains("shared.txt"), "{diff_text}");
        let files = body["files"].as_array().expect("files array");
        assert!(
            files
                .iter()
                .any(|f| f["path"] == "new_only.txt" && f["change"] == "add"),
            "{files:?}"
        );
        assert!(
            !files.iter().any(|f| f["path"] == "shared.txt"),
            "{files:?}"
        );

        let subdir = repo.join("sub");
        fs::create_dir_all(&subdir).expect("mkdir sub");
        run_git(&["config", "diff.relative", "true"]);
        let (s_sub, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj_a.id,
                    "role": "agent",
                    "cwd": subdir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s_sub");
        let route_sub = format!("/api/sessions/{}/diff", s_sub.id);
        let resp = try_handle_batch3(&Method::POST, &route_sub, &ctx_ok)
            .await
            .expect("compare subdir response");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        let diff_text = body["diff"].as_str().expect("diff string");
        assert!(diff_text.contains("+hello-new"), "{diff_text}");
        let files = body["files"].as_array().expect("files array");
        assert!(
            files
                .iter()
                .any(|f| f["path"] == "new_only.txt" && f["change"] == "add"),
            "{files:?}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn compare_diff_caps_untracked_and_truncates_oversized_tracked_diffs() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let base = std::env::temp_dir().join(format!("af-wb-compare-cap-{}", new_uuid()));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .arg("-C")
                .arg(&repo)
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).expect("utf8")
        };
        run_git(&["init"]);
        fs::write(repo.join("tracked.txt"), "seed\n").expect("write tracked");
        fs::write(repo.join("old_mv.txt"), "rename-body\n").expect("write old_mv");
        run_git(&["add", "tracked.txt", "old_mv.txt"]);
        run_git(&["commit", "-m", "seed"]);
        let sha_s1 = run_git(&["rev-parse", "HEAD"]).trim().to_string();
        run_git(&["update-ref", "refs/codeden/checkpoints/s1/0", &sha_s1]);

        let (proj, _) = db
            .create_project(&serde_json::json!({
                "name": "proj-cap",
                "path": repo.display().to_string(),
                "noCommentPolicy": true
            }))
            .expect("create proj");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "cwd": repo.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        db.insert_session_checkpoint(
            &s1.id,
            0,
            "refs/codeden/checkpoints/s1/0",
            &sha_s1,
            None,
            "2026-12-25T00:00:00Z",
        )
        .expect("insert cp");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", s2.id);
        let payload = serde_json::to_vec(&serde_json::json!({
            "kind": "compare",
            "sessionId": s1.id
        }))
        .expect("json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };

        let oversized_untracked = "x".repeat(MAX_UNTRACKED_DIFF_FILE_BYTES + 1024);
        fs::write(repo.join("oversized.txt"), &oversized_untracked).expect("write oversized");
        for idx in 0..(MAX_UNTRACKED_DIFF_FILES + 5) {
            fs::write(repo.join(format!("u_{idx:02}.txt")), "small\n").expect("write small");
        }
        fs::write(
            repo.join("staged_new.rs"),
            "// staged comment\nfn staged() {}\n",
        )
        .expect("write staged_new");
        run_git(&["add", "staged_new.rs"]);
        run_git(&["mv", "old_mv.txt", "new_mv.txt"]);
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare untracked cap");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["truncated"], true, "{body}");
        let files = body["files"].as_array().expect("files array");
        assert!(
            files
                .iter()
                .any(|f| f["path"] == "staged_new.rs" && f["change"] == "add"),
            "{files:?}"
        );
        assert!(
            files
                .iter()
                .any(|f| f["path"] == "new_mv.txt" && f["change"] == "rename"),
            "{files:?}"
        );
        assert_eq!(body["commentPolicy"]["checked"], true, "{body}");
        let violations = body["commentPolicy"]["violations"]
            .as_array()
            .expect("violations array");
        assert!(
            violations.iter().any(|v| v["file"] == "staged_new.rs"),
            "{violations:?}"
        );
        let untracked_count = files
            .iter()
            .filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("u_")))
            .count();
        assert!(
            untracked_count <= MAX_UNTRACKED_DIFF_FILES,
            "{untracked_count}"
        );
        assert!(
            !files.iter().any(|f| f["path"] == "oversized.txt"),
            "{files:?}"
        );
        assert!(files.iter().any(|f| f["path"] == "u_00.txt"), "{files:?}");

        let _ = fs::remove_file(repo.join("oversized.txt"));
        for idx in 0..(MAX_UNTRACKED_DIFF_FILES + 5) {
            let _ = fs::remove_file(repo.join(format!("u_{idx:02}.txt")));
        }

        let line = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n";
        let repeat = (MAX_COMPARE_DIFF_BYTES / line.len()) + 2048;
        let big_tracked = line.repeat(repeat);
        fs::write(repo.join("tracked.txt"), &big_tracked).expect("write big tracked");
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("compare tracked cap");
        let status = resp.status();
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["truncated"], true, "{body}");
        let diff_text = body["diff"].as_str().expect("diff string");
        assert!(
            diff_text.len() <= MAX_COMPARE_DIFF_BYTES,
            "diff len {} > {}",
            diff_text.len(),
            MAX_COMPARE_DIFF_BYTES
        );
        assert!(diff_text.ends_with('\n'), "expected clean line boundary");

        let bad_payload = serde_json::to_vec(&serde_json::json!({
            "fromRef": "refs/heads/does-not-exist-for-test"
        }))
        .expect("json");
        let bad_ctx = Batch3Context {
            body: &bad_payload,
            ..ctx
        };
        let resp = try_handle_batch3(&Method::POST, &route, &bad_ctx)
            .await
            .expect("missing ref response");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json body");
        assert_eq!(body["error"]["code"], "git_diff_failed", "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn session_diff_includes_deterministic_risk_briefing_and_allows_readonly_phone() {
        use af_desk_db::completion_checks::{
            CompletionCheckClose, CreateCompletionCheckChainInput,
        };
        use af_desk_db::project_config::ProjectCheckConfig;
        use af_desk_db::write_sessions::TurnOrigin;
        use af_desk_db::{DeskDb, UsageInitiatorKind};
        use http::Method;
        use http_body_util::BodyExt;

        let base = std::env::temp_dir().join(format!(
            "af-risk-briefing-diff-{}",
            af_desk_db::write::new_uuid()
        ));
        let repo = base.join("repo");
        fs::create_dir_all(repo.join("migrations")).expect("mkdir migrations");
        fs::create_dir_all(repo.join(".agentflow")).expect("mkdir .agentflow");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "init\n").expect("write readme");
        let config_json = serde_json::json!({
            "checks": ["cargo test", "cargo clippy"]
        });
        fs::write(
            repo.join(".agentflow/project.json"),
            serde_json::to_string(&config_json).expect("config json"),
        )
        .expect("write project config");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "initial"]);

        fs::write(
            repo.join("migrations/001_init.sql"),
            "CREATE TABLE t (id INT);\n",
        )
        .expect("write migration");

        let db = Arc::new(
            DeskDb::open(
                &base.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let (proj, _) = db
            .create_project(&serde_json::json!({
                "id": "p-risk",
                "name": "p-risk",
                "path": repo.to_string_lossy(),
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &serde_json::json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "startedBy": { "kind": "user" },
                    "purpose": "test risk briefing",
                    "provider": "codex",
                    "cwd": repo.to_string_lossy(),
                    "baseBranch": "main",
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create session");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &serde_json::json!({ "text": "initial turn" }),
                TurnOrigin::Owner,
            )
            .expect("turn");
        let turn_id = turn["turnId"].as_str().expect("turnId").to_string();
        let thread_id = turn["threadId"].as_str().expect("threadId").to_string();

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", session.id);
        let payload = br#"{}"#;
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: payload,
        };

        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("diff response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body["riskBriefing"]["riskTier"], "human_required", "{body}");
        assert_eq!(
            body["riskBriefing"]["hardestToUndoPaths"][0]["path"],
            "migrations/001_init.sql"
        );
        assert_eq!(
            body["riskBriefing"]["hardestToUndoPaths"][0]["reason"],
            "migration_path"
        );
        assert_eq!(body["riskBriefing"]["verifiedScope"], json!([]));
        assert_eq!(
            body["riskBriefing"]["unverifiedScope"][0]["reason"],
            "no_completion_checks_run"
        );
        assert_eq!(
            body["riskBriefing"]["unverifiedScope"]
                .as_array()
                .expect("unverified array")
                .len(),
            2
        );

        let checks = vec![
            ProjectCheckConfig::Command("cargo test".to_string()),
            ProjectCheckConfig::Command("cargo clippy".to_string()),
        ];
        let hash = af_desk_db::completion_checks::compute_commands_hash(
            ".agentflow/project.json",
            &checks,
        );
        let chain = db
            .create_completion_check_chain(CreateCompletionCheckChainInput {
                project_id: &proj.id,
                session_id: &session.id,
                origin_turn_id: &turn_id,
                origin_thread_id: &thread_id,
                commands_hash: &hash,
                code_fingerprint: None,
                origin_elevation_grant: "owner",
                origin_autonomy: "auto",
                initial_close: None,
            })
            .expect("create chain")
            .expect("chain inserted");
        let initial_fp = crate::completion_checks::compute_code_fingerprint(&repo)
            .await
            .expect("initial fingerprint");
        db.try_start_completion_check(&chain.id, None)
            .expect("start chain");
        db.finish_completion_check_close(
            &chain.id,
            0,
            CompletionCheckClose::passed().with_code_fingerprint(Some(&initial_fp)),
        )
        .expect("close passed");

        let resp_after = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("diff response after check");
        assert_eq!(resp_after.status(), StatusCode::OK);
        let body_after: Value = serde_json::from_slice(
            &resp_after
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        let verified = body_after["riskBriefing"]["verifiedScope"]
            .as_array()
            .expect("verifiedScope");
        assert_eq!(verified.len(), 2, "{body_after}");
        assert_eq!(body_after["riskBriefing"]["unverifiedScope"], json!([]));

        let issued = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-test".to_string(),
            crate::http_primitives::SCOPE_MOBILE_READONLY.to_string(),
        );
        let exchanged = b2
            .exchange_pair_code(crate::batch2_state::PairExchangeInput {
                code: issued.code,
                device_name: "ro-risk-briefing".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(crate::http_primitives::SCOPE_MOBILE_READONLY.to_string()),
                env: Some("env-test".to_string()),
                host: Some("127.0.0.1".to_string()),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: Some(vec![proj.id.clone()]),
                requested_platforms: None,
            })
            .expect("exchange pair code");
        assert!(
            b2.set_mobile_session_allowed_projects(&exchanged.session_id, vec![proj.id.clone()])
        );
        let ro_ctx = Batch3Context {
            actor: crate::http_primitives::SCOPE_MOBILE_READONLY,
            bearer_token: Some(&exchanged.session_token),
            ..ctx
        };
        let restricted =
            crate::approved_recall::RecallProjectScope::from_allowed(Some(vec![proj.id.clone()]));
        let resp_ro_unapproved = crate::mobile_project_guard::with_request_scope(
            restricted.clone(),
            try_handle_batch3(&Method::POST, &route, &ro_ctx),
        )
        .await
        .expect("readonly unapproved diff response");
        assert_eq!(resp_ro_unapproved.status(), StatusCode::OK);
        let body_ro_unapproved: Value = serde_json::from_slice(
            &resp_ro_unapproved
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_ro_unapproved["riskBriefing"]["riskTier"],
            "human_required"
        );
        let ro_unapproved_verified = body_ro_unapproved["riskBriefing"]["verifiedScope"]
            .as_array()
            .expect("ro unapproved verified");
        assert_eq!(ro_unapproved_verified.len(), 1, "{body_ro_unapproved}");
        assert!(ro_unapproved_verified[0].get("command").is_none());

        db.save_project_completion_checks(&base, &proj.id, true, Some(&hash))
            .expect("approve project checks");
        let resp_ro = crate::mobile_project_guard::with_request_scope(
            restricted,
            try_handle_batch3(&Method::POST, &route, &ro_ctx),
        )
        .await
        .expect("readonly approved diff response");
        assert_eq!(resp_ro.status(), StatusCode::OK);
        let body_ro: Value = serde_json::from_slice(
            &resp_ro
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body_ro["riskBriefing"]["riskTier"], "human_required");
        assert_eq!(
            body_ro["riskBriefing"]["verifiedScope"]
                .as_array()
                .expect("verified")
                .len(),
            2
        );

        fs::write(repo.join("README.md"), "edited after pass\n").expect("edit after pass");
        let resp_stale = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("diff response after edit");
        assert_eq!(resp_stale.status(), StatusCode::OK);
        let body_stale: Value = serde_json::from_slice(
            &resp_stale
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body_stale["riskBriefing"]["verifiedScope"], json!([]));
        assert_eq!(
            body_stale["riskBriefing"]["unverifiedScope"][0]["status"], "stale",
            "{body_stale}"
        );
        assert_eq!(
            body_stale["riskBriefing"]["unverifiedScope"][0]["reason"], "code_changed",
            "{body_stale}"
        );

        run_git(&["checkout", "--", "README.md"]);
        fs::remove_file(repo.join("migrations/001_init.sql")).expect("rm migration");
        fs::write(repo.join("README.md"), "simple text edit\n").expect("simple readme edit");
        let resp_doc = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("doc diff response");
        assert_eq!(resp_doc.status(), StatusCode::OK);
        let body_doc: Value = serde_json::from_slice(
            &resp_doc
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body_doc["riskBriefing"]["riskTier"], "low", "{body_doc}");
        assert_eq!(
            body_doc["riskBriefing"]["hardestToUndoPaths"],
            json!([]),
            "{body_doc}"
        );

        run_git(&["checkout", "--", "README.md"]);
        for (rel, content) in [
            ("design/SPEC/CONTRACTS.md", "contract v1\n"),
            ("app/packages/contracts/user.ts", "export type U = 1;\n"),
            ("tools/check-adr-ci.sh", "#!/bin/sh\necho ok\n"),
            ("server-rs/crates/af-adr-lint/src/lib.rs", "pub fn f() {}\n"),
            ("server-rs/Cargo.toml", "[package]\nname = \"x\"\n"),
            ("docs/before.md", "hello\n"),
            ("notes/old file 한글.txt", "bye\n"),
            ("migrations/001_init.sql", "CREATE TABLE t (id INT);\n"),
        ] {
            let path = repo.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(&path, content).expect("write fixture");
        }
        let assets_dir = repo.join("assets");
        fs::create_dir_all(&assets_dir).expect("mkdir assets");
        fs::write(
            assets_dir.join("logo.png"),
            [0x89u8, 0x50, 0x4e, 0x47, 0x00, 0x01],
        )
        .expect("write binary fixture");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "user fixtures"]);

        for (rel, content) in [
            ("design/SPEC/CONTRACTS.md", "contract v2\n"),
            ("app/packages/contracts/user.ts", "export type U = 2;\n"),
            ("tools/check-adr-ci.sh", "#!/bin/sh\necho v2\n"),
            (
                "server-rs/crates/af-adr-lint/src/lib.rs",
                "pub fn f() { let _ = 1; }\n",
            ),
            (
                "server-rs/Cargo.toml",
                "[package]\nname = \"x\"\nversion = \"0.2.0\"\n",
            ),
        ] {
            fs::write(repo.join(rel), content).expect("modify fixture");
        }
        let resp_user_repo = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("user repo diff response");
        assert_eq!(resp_user_repo.status(), StatusCode::OK);
        let body_user_repo: Value = serde_json::from_slice(
            &resp_user_repo
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_user_repo["riskBriefing"]["riskTier"], "standard",
            "{body_user_repo}"
        );
        assert_eq!(
            body_user_repo["riskBriefing"]["hardestToUndoPaths"],
            json!([]),
            "{body_user_repo}"
        );

        let af_dir = repo.join(".agent-flow");
        fs::create_dir_all(&af_dir).expect("mkdir .agent-flow");
        fs::write(af_dir.join("INSTRUCTIONS.md"), "rules v1\n").expect("write instructions");
        run_git(&["add", ".agent-flow/INSTRUCTIONS.md"]);
        run_git(&["commit", "-m", "add agent-flow instructions"]);
        run_git(&["checkout", "--", "."]);
        fs::write(af_dir.join("INSTRUCTIONS.md"), "rules v2\n").expect("edit instructions");
        let resp_af_rule = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("agent-flow rule diff response");
        assert_eq!(resp_af_rule.status(), StatusCode::OK);
        let body_af_rule: Value = serde_json::from_slice(
            &resp_af_rule
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_af_rule["riskBriefing"]["riskTier"], "human_required",
            "{body_af_rule}"
        );
        assert_eq!(
            body_af_rule["riskBriefing"]["hardestToUndoPaths"][0]["path"],
            ".agent-flow/INSTRUCTIONS.md",
            "{body_af_rule}"
        );
        assert_eq!(
            body_af_rule["riskBriefing"]["hardestToUndoPaths"][0]["reason"], "policy_path",
            "{body_af_rule}"
        );

        run_git(&["checkout", "--", "."]);
        run_git(&["mv", "docs/before.md", "docs/after.md"]);
        let resp_rename = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("rename diff response");
        assert_eq!(resp_rename.status(), StatusCode::OK);
        let body_rename: Value = serde_json::from_slice(
            &resp_rename
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_rename["riskBriefing"]["hardestToUndoPaths"],
            json!([]),
            "{body_rename}"
        );
        assert_eq!(
            body_rename["riskBriefing"]["riskTier"], "low",
            "{body_rename}"
        );

        run_git(&["reset", "--hard", "HEAD"]);
        fs::remove_file(repo.join("notes/old file 한글.txt")).expect("rm unicode file");
        let resp_del_only = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("single delete diff response");
        assert_eq!(resp_del_only.status(), StatusCode::OK);
        let body_del_only: Value = serde_json::from_slice(
            &resp_del_only
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_del_only["riskBriefing"]["riskTier"], "human_required",
            "{body_del_only}"
        );
        assert_eq!(
            body_del_only["riskBriefing"]["hardestToUndoPaths"],
            json!([{ "path": "notes/old file 한글.txt", "reason": "deleted_path" }]),
            "{body_del_only}"
        );

        fs::remove_file(repo.join("assets/logo.png")).expect("rm binary file");
        fs::remove_file(repo.join("migrations/001_init.sql")).expect("rm migration file");
        fs::write(repo.join("README.md"), "mixed edit and delete\n").expect("mixed edit");
        let resp_del = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("delete diff response");
        assert_eq!(resp_del.status(), StatusCode::OK);
        let body_del: Value = serde_json::from_slice(
            &resp_del
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_del["riskBriefing"]["riskTier"], "human_required",
            "{body_del}"
        );
        let del_paths: Vec<(String, String)> = body_del["riskBriefing"]["hardestToUndoPaths"]
            .as_array()
            .expect("hardestToUndoPaths")
            .iter()
            .map(|entry| {
                (
                    entry["path"].as_str().expect("path").to_string(),
                    entry["reason"].as_str().expect("reason").to_string(),
                )
            })
            .collect();
        assert_eq!(
            del_paths,
            vec![
                (
                    "migrations/001_init.sql".to_string(),
                    "migration_path".to_string()
                ),
                ("assets/logo.png".to_string(), "deleted_path".to_string()),
                (
                    "notes/old file 한글.txt".to_string(),
                    "deleted_path".to_string()
                ),
            ],
            "{body_del}"
        );

        run_git(&["reset", "--hard", "HEAD"]);
        for rel in [
            "server-rs/crates/af-desk-server/Cargo.toml",
            "server-rs/crates/af-review-gate/Cargo.toml",
        ] {
            let path = repo.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir marker");
            fs::write(&path, "[package]\nname = \"marker\"\n").expect("write marker");
        }
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "self repo markers"]);
        fs::write(repo.join("design/SPEC/CONTRACTS.md"), "contract v3\n").expect("edit contract");
        let resp_self_repo = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("self repo diff response");
        assert_eq!(resp_self_repo.status(), StatusCode::OK);
        let body_self_repo: Value = serde_json::from_slice(
            &resp_self_repo
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_self_repo["riskBriefing"]["riskTier"], "human_required",
            "{body_self_repo}"
        );
        assert_eq!(
            body_self_repo["riskBriefing"]["hardestToUndoPaths"][0]["path"],
            "design/SPEC/CONTRACTS.md",
            "{body_self_repo}"
        );
        assert_eq!(
            body_self_repo["riskBriefing"]["hardestToUndoPaths"][0]["reason"], "policy_path",
            "{body_self_repo}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn historical_risk_inputs_preserve_patchless_deletes_and_mark_incomplete() {
        let evidence = json!({
            "truncated": false,
            "files": [
                {
                    "state": "applied",
                    "action": "delete",
                    "path": "/repo/migrations/001.sql"
                },
                {
                    "state": "applied",
                    "action": "modify",
                    "path": "/repo/.github/workflows/ci.yml",
                    "patch": "@@ -1 +1 @@\n-a\n+b\n"
                },
                {
                    "state": "applied",
                    "action": "rename",
                    "path": "/repo/docs/renamed.md",
                    "patch": "@@ -1 +1 @@\n-a\n+b\n"
                }
            ]
        });
        let (risk_files, incomplete) = super::extract_historical_risk_inputs(&evidence);
        assert!(incomplete);
        let briefing = crate::diff_risk_briefing::build_risk_briefing(
            &crate::diff_risk_briefing::RiskBriefingInput {
                files: &risk_files,
                repo_root: Some(Path::new("/repo")),
                diff_incomplete: incomplete,
                configured_commands: &[],
                configured_hash: None,
                hide_commands: false,
                latest_chain: None,
                latest_non_check_turn_id: None,
                target_turn_id: None,
                current_code_fingerprint: None,
                enforce_code_fingerprint: false,
                lookup_error: false,
            },
        );
        assert!(briefing.diff_incomplete);
        assert_eq!(
            briefing.risk_tier,
            af_review_gate::tier::RiskTier::HumanRequired
        );
        let paths: Vec<&str> = briefing
            .hardest_to_undo_paths
            .iter()
            .map(|p| p.path.as_str())
            .collect();
        assert_eq!(
            paths,
            vec!["migrations/001.sql", ".github/workflows/ci.yml"]
        );
    }

    #[test]
    fn latest_chain_lookup_matches_auto_turn_ids_and_attributes_last_code_turn() {
        use af_desk_db::completion_checks::{
            CompletionCheckClose, CompletionCheckFailureSummary, CreateCompletionCheckChainInput,
            EnqueueRetryTurnInput, EnqueueRetryTurnOutcome,
        };
        use af_desk_db::write_sessions::TurnOrigin;
        use af_desk_db::{DeskDb, UsageInitiatorKind};

        let base = std::env::temp_dir().join(format!(
            "af-risk-briefing-retry-{}",
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&base).expect("mkdir base");
        let db = DeskDb::open(
            &base.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let (proj, _) = db
            .create_project(&json!({
                "id": "p-retry",
                "name": "p-retry",
                "path": base.to_string_lossy(),
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "startedBy": { "kind": "user" },
                    "purpose": "retry attribution test",
                    "provider": "codex",
                    "cwd": base.to_string_lossy(),
                    "baseBranch": "main",
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("session");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "origin turn" }),
                TurnOrigin::Owner,
            )
            .expect("turn");
        let origin_turn_id = turn["turnId"].as_str().expect("turnId").to_string();
        let thread_id = turn["threadId"].as_str().expect("threadId").to_string();

        let chain = db
            .create_completion_check_chain(CreateCompletionCheckChainInput {
                project_id: &proj.id,
                session_id: &session.id,
                origin_turn_id: &origin_turn_id,
                origin_thread_id: &thread_id,
                commands_hash: "hash-1",
                code_fingerprint: Some("fp-0"),
                origin_elevation_grant: "owner",
                origin_autonomy: "full",
                initial_close: None,
            })
            .expect("create chain")
            .expect("chain");
        db.try_start_completion_check(&chain.id, None)
            .expect("start chain 1");
        let failures = vec![CompletionCheckFailureSummary {
            index: 0,
            command: "cargo test".to_string(),
            exit_code: Some(1),
            timed_out: false,
            log_tail_bytes: 12,
        }];
        let EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } = db
            .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
                chain_id: &chain.id,
                expected_returned_count: 0,
                code_fingerprint: "fp-0",
                stable_code_fingerprint: Some("fp-0"),
                failure_signature: "sig-0",
                failures: &failures,
                prompt: "fix failure",
                origin_thread_id: &thread_id,
                origin_elevation_grant: "owner",
            })
            .expect("enqueue retry")
        else {
            panic!("expected retry turn enqueued");
        };
        let unchanged_chain = db
            .create_completion_check_chain(CreateCompletionCheckChainInput {
                project_id: &proj.id,
                session_id: &session.id,
                origin_turn_id: "turn-unchanged",
                origin_thread_id: &thread_id,
                commands_hash: "hash-1",
                code_fingerprint: Some("fp-u"),
                origin_elevation_grant: "owner",
                origin_autonomy: "full",
                initial_close: None,
            })
            .expect("create unchanged chain")
            .expect("unchanged chain");
        db.try_start_completion_check(&unchanged_chain.id, None)
            .expect("start unchanged chain");
        let EnqueueRetryTurnOutcome::Enqueued {
            auto_turn_id: unchanged_auto_id,
            ..
        } = db
            .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
                chain_id: &unchanged_chain.id,
                expected_returned_count: 0,
                code_fingerprint: "fp-u",
                stable_code_fingerprint: Some("fp-u"),
                failure_signature: "sig-u",
                failures: &failures,
                prompt: "fix failure",
                origin_thread_id: &thread_id,
                origin_elevation_grant: "owner",
            })
            .expect("enqueue unchanged retry")
        else {
            panic!("expected unchanged retry enqueued");
        };
        db.try_start_completion_check_auto_turn(
            &unchanged_chain.id,
            &unchanged_auto_id,
            af_desk_db::completion_checks::AutoTurnGate::Allow,
        )
        .expect("start unchanged auto turn");
        let unchanged_closed = db
            .finish_completion_check_auto_turn(
                &unchanged_chain.id,
                af_desk_db::completion_checks::AutoTurnEnd::Unchanged,
                None,
                &thread_id,
            )
            .expect("finish unchanged auto turn")
            .expect("unchanged closed record");
        let cmds = vec!["cargo test".to_string()];
        let unchanged_briefing = crate::diff_risk_briefing::build_risk_briefing(
            &crate::diff_risk_briefing::RiskBriefingInput {
                files: &[],
                repo_root: None,
                diff_incomplete: false,
                configured_commands: &cmds,
                configured_hash: Some("hash-1"),
                hide_commands: false,
                latest_chain: Some(&unchanged_closed),
                latest_non_check_turn_id: Some("turn-unchanged"),
                target_turn_id: None,
                current_code_fingerprint: Some("fp-u"),
                enforce_code_fingerprint: true,
                lookup_error: false,
            },
        );
        assert!(unchanged_briefing.verified_scope.is_empty());
        assert_eq!(unchanged_briefing.unverified_scope[0].status, "failed");
        assert_eq!(unchanged_briefing.unverified_scope[0].exit_code, Some(1));
        assert_eq!(
            unchanged_briefing.unverified_scope[0].reason.as_deref(),
            Some(af_desk_db::completion_checks::REASON_NO_PROGRESS)
        );
        db.try_start_completion_check_auto_turn(
            &chain.id,
            &auto_turn_id,
            af_desk_db::completion_checks::AutoTurnGate::Allow,
        )
        .expect("start auto turn");
        db.finish_completion_check_auto_turn(
            &chain.id,
            af_desk_db::completion_checks::AutoTurnEnd::Changed {
                code_fingerprint: "fp-1",
            },
            None,
            &thread_id,
        )
        .expect("finish auto turn");
        db.try_start_completion_check(&chain.id, None)
            .expect("start chain 2");
        db.finish_completion_check_close(
            &chain.id,
            1,
            CompletionCheckClose::passed().with_code_fingerprint(Some("fp-1")),
        )
        .expect("close passed");

        let for_origin = db
            .get_latest_completion_check_chain_for_session(&session.id, Some(&origin_turn_id))
            .expect("query origin")
            .expect("chain for origin");
        let for_auto = db
            .get_latest_completion_check_chain_for_session(&session.id, Some(&auto_turn_id))
            .expect("query auto")
            .expect("chain for auto");
        assert_eq!(for_origin.id, for_auto.id);

        let origin_briefing = crate::diff_risk_briefing::build_risk_briefing(
            &crate::diff_risk_briefing::RiskBriefingInput {
                files: &[],
                repo_root: None,
                diff_incomplete: false,
                configured_commands: &cmds,
                configured_hash: Some("hash-1"),
                hide_commands: false,
                latest_chain: Some(&for_origin),
                latest_non_check_turn_id: None,
                target_turn_id: Some(&origin_turn_id),
                current_code_fingerprint: None,
                enforce_code_fingerprint: false,
                lookup_error: false,
            },
        );
        assert!(origin_briefing.verified_scope.is_empty());
        assert_eq!(
            origin_briefing.unverified_scope[0].reason.as_deref(),
            Some(crate::diff_risk_briefing::REASON_SUPERSEDED_BY_RETRY)
        );

        let auto_briefing = crate::diff_risk_briefing::build_risk_briefing(
            &crate::diff_risk_briefing::RiskBriefingInput {
                files: &[],
                repo_root: None,
                diff_incomplete: false,
                configured_commands: &cmds,
                configured_hash: Some("hash-1"),
                hide_commands: false,
                latest_chain: Some(&for_auto),
                latest_non_check_turn_id: None,
                target_turn_id: Some(&auto_turn_id),
                current_code_fingerprint: None,
                enforce_code_fingerprint: false,
                lookup_error: false,
            },
        );
        assert_eq!(auto_briefing.verified_scope.len(), 1);
        assert_eq!(auto_briefing.verified_scope[0].status, "passed");
        assert!(auto_briefing.unverified_scope.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn untracked_symlink_marks_diff_incomplete_and_human_required() {
        use af_desk_db::{DeskDb, UsageInitiatorKind};
        use http::Method;
        use http_body_util::BodyExt;
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "af-risk-briefing-symlink-{}",
            af_desk_db::write::new_uuid()
        ));
        let repo = base.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {:?} failed", args);
        };
        run_git(&["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "init\n").expect("write readme");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "initial"]);
        symlink(repo.join("README.md"), repo.join("link.md")).expect("symlink");

        let db = Arc::new(
            DeskDb::open(
                &base.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let (proj, _) = db
            .create_project(&json!({
                "id": "p-sym",
                "name": "p-sym",
                "path": repo.to_string_lossy(),
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "startedBy": { "kind": "user" },
                    "purpose": "symlink incomplete test",
                    "provider": "codex",
                    "cwd": repo.to_string_lossy(),
                    "baseBranch": "main",
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("session");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", session.id);
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: br#"{}"#,
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("diff response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body["riskBriefing"]["diffIncomplete"], true, "{body}");
        assert_eq!(body["riskBriefing"]["riskTier"], "human_required", "{body}");

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn historical_diff_subdir_session_normalizes_against_git_toplevel_and_flags_external() {
        use af_desk_db::write_sessions::TurnOrigin;
        use af_desk_db::{DeskDb, UsageInitiatorKind};
        use http::Method;
        use http_body_util::BodyExt;

        let base = std::env::temp_dir().join(format!(
            "af-risk-briefing-hist-{}",
            af_desk_db::write::new_uuid()
        ));
        let mono = base.join("mono");
        let app = mono.join("app");
        fs::create_dir_all(&app).expect("mkdir app");
        let run_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(&mono)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git");
            assert!(out.status.success(), "git {:?} failed", args);
        };
        run_git(&["init", "-b", "main"]);
        fs::write(app.join("index.ts"), "export const x = 1;\n").expect("write");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "initial"]);

        let db = Arc::new(
            DeskDb::open(
                &base.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let (proj, _) = db
            .create_project(&json!({
                "id": "p-mono",
                "name": "p-mono",
                "path": app.to_string_lossy(),
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "role": "agent",
                    "startedBy": { "kind": "user" },
                    "purpose": "subdir historical diff",
                    "provider": "codex",
                    "cwd": app.to_string_lossy(),
                    "baseBranch": "main",
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("session");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "edit workflow" }),
                TurnOrigin::Owner,
            )
            .expect("turn");
        let turn_id = turn["turnId"].as_str().expect("turnId").to_string();
        let thread_id = turn["threadId"].as_str().expect("threadId").to_string();
        let wf_abs = mono
            .join(".github/workflows/release.yml")
            .to_string_lossy()
            .into_owned();
        let item_data = json!({
            "kind": "assistant_message",
            "text": "updated release workflow",
            "fileEvidence": {
                "truncated": false,
                "files": [
                    {
                        "state": "applied",
                        "action": "edit",
                        "path": wf_abs,
                        "patch": "@@ -1 +1 @@\n-a\n+b\n"
                    }
                ]
            }
        });
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (id, session_id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('item-evidence-1', ?1, ?2, ?3, 99, 'assistant_message', 'completed', ?4, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                af_desk_db::rusqlite::params![
                    session.id,
                    thread_id,
                    turn_id,
                    serde_json::to_string(&item_data).expect("item json")
                ],
            )?;
            Ok(())
        })
        .expect("insert evidence item");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let route = format!("/api/sessions/{}/diff", session.id);
        let payload = serde_json::to_vec(&json!({ "kind": "turn", "turnId": turn_id }))
            .expect("payload json");
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &base,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &payload,
        };
        let resp = try_handle_batch3(&Method::POST, &route, &ctx)
            .await
            .expect("historical diff response");
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(body["riskBriefing"]["riskTier"], "human_required", "{body}");
        assert_eq!(body["riskBriefing"]["diffIncomplete"], false, "{body}");
        assert_eq!(
            body["riskBriefing"]["hardestToUndoPaths"][0]["path"], ".github/workflows/release.yml",
            "{body}"
        );

        let ext = crate::diff_risk_briefing::build_risk_briefing(
            &crate::diff_risk_briefing::RiskBriefingInput {
                files: &[json!({ "path": "../outside.rs", "change": "modify", "binary": false })],
                repo_root: Some(&mono),
                diff_incomplete: false,
                configured_commands: &[],
                configured_hash: None,
                hide_commands: false,
                latest_chain: None,
                latest_non_check_turn_id: None,
                target_turn_id: None,
                current_code_fingerprint: None,
                enforce_code_fingerprint: false,
                lookup_error: false,
            },
        );
        assert!(ext.diff_incomplete);
        assert_eq!(ext.risk_tier, af_review_gate::tier::RiskTier::HumanRequired);

        let self_root = base.join("self-repo");
        let self_app = self_root.join("app");
        let deleted_wt = base.join("deleted-wt");
        for rel in [
            "app/index.ts",
            "server-rs/crates/af-desk-server/Cargo.toml",
            "server-rs/crates/af-review-gate/Cargo.toml",
            "design/SPEC/CONTRACTS.md",
        ] {
            let p = self_root.join(rel);
            fs::create_dir_all(p.parent().expect("parent")).expect("mkdir self");
            fs::write(&p, "fixture\n").expect("write self");
        }
        let run_self_git = |args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(&self_root)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git self");
            assert!(out.status.success(), "git self {:?} failed", args);
        };
        run_self_git(&["init", "-b", "main"]);
        run_self_git(&["add", "."]);
        run_self_git(&["commit", "-m", "init self repo"]);
        run_self_git(&[
            "worktree",
            "add",
            "-b",
            "hist-wt",
            deleted_wt.to_str().expect("wt str"),
        ]);
        let (self_proj, _) = db
            .create_project(&json!({
                "id": "p-self-hist",
                "name": "p-self-hist",
                "path": self_app.to_string_lossy(),
            }))
            .expect("self project");
        let (wt_session, _) = db
            .create_session(
                &json!({
                    "projectId": self_proj.id,
                    "role": "agent",
                    "startedBy": { "kind": "user" },
                    "purpose": "deleted worktree historical diff",
                    "provider": "codex",
                    "cwd": deleted_wt.to_string_lossy(),
                    "worktreePath": deleted_wt.to_string_lossy(),
                    "baseBranch": "main",
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("wt session");
        let wt_turn = db
            .append_session_turn_message(
                &wt_session.id,
                "messages",
                &json!({ "text": "edit contracts" }),
                TurnOrigin::Owner,
            )
            .expect("wt turn");
        let wt_turn_id = wt_turn["turnId"].as_str().expect("wt turnId").to_string();
        let wt_thread_id = wt_turn["threadId"]
            .as_str()
            .expect("wt threadId")
            .to_string();
        let wt_contract_abs = deleted_wt
            .join("design/SPEC/CONTRACTS.md")
            .to_string_lossy()
            .into_owned();
        let wt_item_data = json!({
            "kind": "assistant_message",
            "text": "updated contracts",
            "fileEvidence": {
                "truncated": false,
                "files": [
                    {
                        "state": "applied",
                        "action": "edit",
                        "path": wt_contract_abs,
                        "patch": "@@ -1 +1 @@\n-old\n+new\n"
                    }
                ]
            }
        });
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (id, session_id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('item-evidence-wt-1', ?1, ?2, ?3, 99, 'assistant_message', 'completed', ?4, '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z')",
                af_desk_db::rusqlite::params![
                    wt_session.id,
                    wt_thread_id,
                    wt_turn_id,
                    serde_json::to_string(&wt_item_data).expect("wt item json")
                ],
            )?;
            Ok(())
        })
        .expect("insert wt evidence item");
        fs::remove_dir_all(&deleted_wt).expect("delete worktree dir");
        let wt_route = format!("/api/sessions/{}/diff", wt_session.id);
        let wt_payload = serde_json::to_vec(&json!({ "kind": "turn", "turnId": wt_turn_id }))
            .expect("wt payload");
        let wt_ctx = Batch3Context {
            body: &wt_payload,
            ..ctx
        };
        let resp_wt = try_handle_batch3(&Method::POST, &wt_route, &wt_ctx)
            .await
            .expect("deleted worktree historical diff");
        assert_eq!(resp_wt.status(), StatusCode::OK);
        let body_wt: Value = serde_json::from_slice(
            &resp_wt
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(
            body_wt["riskBriefing"]["riskTier"], "human_required",
            "{body_wt}"
        );
        assert_eq!(
            body_wt["riskBriefing"]["diffIncomplete"], false,
            "{body_wt}"
        );
        assert_eq!(
            body_wt["riskBriefing"]["hardestToUndoPaths"][0]["path"], "design/SPEC/CONTRACTS.md",
            "{body_wt}"
        );
        assert_eq!(
            body_wt["riskBriefing"]["hardestToUndoPaths"][0]["reason"], "policy_path",
            "{body_wt}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn file_read_paths_match_subdir_nested_sibling_worktree_and_normal_roots() {
        use af_desk_db::write_sessions::TurnOrigin;
        use af_desk_db::{DeskDb, UsageInitiatorKind};
        use http::Method;
        use http_body_util::BodyExt;

        let base = std::env::temp_dir().join(format!(
            "af-file-read-paths-{}",
            af_desk_db::write::new_uuid()
        ));
        let mono = base.join("mono");
        let api_dir = mono.join("packages/api");
        let api_v2_dir = mono.join("packages/api-v2");
        let nested_api_dir = api_dir.join("packages/api");
        let wt_dir = base.join("worktree-s1");
        fs::create_dir_all(api_dir.join("src")).expect("mkdir api src");
        fs::create_dir_all(api_v2_dir.join("src")).expect("mkdir api-v2 src");
        fs::create_dir_all(nested_api_dir.join("src")).expect("mkdir nested api src");

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = crate::git_env::git_std_command()
                .args(args)
                .current_dir(cwd)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} in {:?} failed: {:?}",
                args,
                cwd,
                out
            );
        };
        run_git(&mono, &["init", "-b", "main"]);
        fs::write(api_dir.join("src/lib.rs"), "pub fn real_api() {}\n").expect("write api lib");
        fs::write(api_dir.join("src/deleted.rs"), "pub fn gone() {}\n").expect("write deleted");
        fs::write(
            nested_api_dir.join("src/lib.rs"),
            "pub fn nested_api() {}\n",
        )
        .expect("write nested lib");
        fs::write(api_v2_dir.join("src/lib.rs"), "pub fn sibling_v2() {}\n")
            .expect("write sibling v2");
        fs::write(mono.join("README.md"), "root readme\n").expect("write readme");
        run_git(&mono, &["add", "."]);
        run_git(&mono, &["commit", "-m", "base"]);

        run_git(
            &mono,
            &[
                "worktree",
                "add",
                "-b",
                "wt-branch",
                wt_dir.to_str().expect("wt str"),
            ],
        );
        fs::write(
            wt_dir.join("packages/api/src/lib.rs"),
            "pub fn wt_api() {}\n",
        )
        .expect("write wt api");
        fs::write(wt_dir.join("wt_new.txt"), "wt new\n").expect("write wt new");

        fs::write(api_dir.join("src/lib.rs"), "pub fn real_api_v2() {}\n").expect("edit api lib");
        fs::write(
            api_dir.join("src/untracked_sub.rs"),
            "pub fn untracked_sub() {}\n",
        )
        .expect("write untracked");
        fs::remove_file(api_dir.join("src/deleted.rs")).expect("delete file");
        fs::write(
            nested_api_dir.join("src/lib.rs"),
            "pub fn nested_api_v2() {}\n",
        )
        .expect("edit nested lib");
        fs::write(
            api_v2_dir.join("src/lib.rs"),
            "pub fn sibling_v2_mod() {}\n",
        )
        .expect("edit sibling v2");
        fs::write(mono.join("README.md"), "root readme edited\n").expect("edit readme");
        #[cfg(unix)]
        {
            fs::write(api_dir.join("back\\slash.txt"), "backslash body\n")
                .expect("write backslash");
            std::os::unix::fs::symlink(
                api_v2_dir.join("src/lib.rs"),
                api_dir.join("src/escape_link.rs"),
            )
            .expect("symlink escape");
        }

        let db = Arc::new(
            DeskDb::open(
                &base.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let (sub_proj, _) = db
            .create_project(&json!({
                "id": "p-api",
                "name": "p-api",
                "path": api_dir.to_string_lossy(),
            }))
            .expect("create sub project");
        let (root_proj, _) = db
            .create_project(&json!({
                "id": "p-root",
                "name": "p-root",
                "path": mono.to_string_lossy(),
            }))
            .expect("create root project");
        let (s_sub, _) = db
            .create_session(
                &json!({
                    "projectId": sub_proj.id,
                    "role": "agent",
                    "provider": "codex",
                    "cwd": api_dir.to_string_lossy(),
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create s_sub");
        let (s_wt, _) = db
            .create_session(
                &json!({
                    "projectId": root_proj.id,
                    "role": "agent",
                    "provider": "codex",
                    "cwd": wt_dir.to_string_lossy(),
                    "worktreePath": wt_dir.to_string_lossy(),
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create s_wt");
        let (s_root, _) = db
            .create_session(
                &json!({
                    "projectId": root_proj.id,
                    "role": "agent",
                    "provider": "codex",
                    "cwd": mono.to_string_lossy(),
                }),
                UsageInitiatorKind::Owner,
            )
            .expect("create s_root");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let call = |method: Method, route: &str, body: &'static [u8]| {
            let model_discovery = &model_discovery;
            let db = &db;
            let b2 = &b2;
            let b3 = &b3;
            let b4 = &b4;
            let base = &base;
            let host_state = &host_state;
            let ingress = &ingress;
            let route = route.to_string();
            async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db,
                    b2,
                    state: b3,
                    realtime: b4,
                    data_dir: base,
                    host_state,
                    ingress_mode: ingress,
                    actor: "desktop_owner:local-human",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body,
                };
                let resp = try_handle_batch3(&method, &route, &ctx)
                    .await
                    .expect("handled");
                assert_eq!(resp.status(), StatusCode::OK, "{route}");
                serde_json::from_slice::<Value>(
                    &resp
                        .into_body()
                        .collect()
                        .await
                        .expect("collect")
                        .to_bytes(),
                )
                .expect("json")
            }
        };

        let find_entry = |resp: &Value, path: &str| -> Value {
            resp["files"]
                .as_array()
                .expect("files")
                .iter()
                .find(|f| f["path"] == path)
                .cloned()
                .unwrap_or_else(|| panic!("missing {path} in {resp}"))
        };

        let sub_status = call(
            Method::GET,
            &format!("/api/sessions/{}/git/status", s_sub.id),
            b"",
        )
        .await;
        let sub_diff = call(
            Method::POST,
            &format!("/api/sessions/{}/diff", s_sub.id),
            br#"{"kind":"uncommitted"}"#,
        )
        .await;
        for resp in [&sub_status, &sub_diff] {
            let tracked = find_entry(resp, "packages/api/src/lib.rs");
            assert_eq!(tracked["sessionPath"], "src/lib.rs", "{tracked}");
            assert_eq!(tracked["projectPath"], "src/lib.rs", "{tracked}");

            let untracked = find_entry(resp, "packages/api/src/untracked_sub.rs");
            assert_eq!(
                untracked["sessionPath"], "src/untracked_sub.rs",
                "{untracked}"
            );
            assert_eq!(
                untracked["projectPath"], "src/untracked_sub.rs",
                "{untracked}"
            );

            let nested = find_entry(resp, "packages/api/packages/api/src/lib.rs");
            assert_eq!(nested["sessionPath"], "packages/api/src/lib.rs", "{nested}");
            assert_eq!(nested["projectPath"], "packages/api/src/lib.rs", "{nested}");

            let sibling = find_entry(resp, "packages/api-v2/src/lib.rs");
            assert!(sibling.get("sessionPath").is_none(), "{sibling}");
            assert!(sibling.get("projectPath").is_none(), "{sibling}");

            let outside = find_entry(resp, "README.md");
            assert!(outside.get("sessionPath").is_none(), "{outside}");
            assert!(outside.get("projectPath").is_none(), "{outside}");

            let deleted = find_entry(resp, "packages/api/src/deleted.rs");
            assert!(deleted.get("sessionPath").is_none(), "{deleted}");
            assert!(deleted.get("projectPath").is_none(), "{deleted}");

            #[cfg(unix)]
            {
                if let Some(escaped) = resp["files"]
                    .as_array()
                    .expect("files")
                    .iter()
                    .find(|f| f["path"] == "packages/api/src/escape_link.rs")
                {
                    assert!(escaped.get("sessionPath").is_none(), "{escaped}");
                    assert!(escaped.get("projectPath").is_none(), "{escaped}");
                }
                if let Some(bs) = resp["files"]
                    .as_array()
                    .expect("files")
                    .iter()
                    .find(|f| f["path"] == "packages/api/back\\slash.txt")
                {
                    assert_eq!(bs["sessionPath"], "back\\slash.txt", "{bs}");
                    assert!(bs.get("projectPath").is_none(), "{bs}");
                }
            }
        }
        #[cfg(unix)]
        {
            let escaped = find_entry(&sub_status, "packages/api/src/escape_link.rs");
            assert!(escaped.get("sessionPath").is_none(), "{escaped}");
            assert!(escaped.get("projectPath").is_none(), "{escaped}");

            let bs = find_entry(&sub_status, "packages/api/back\\slash.txt");
            assert_eq!(bs["sessionPath"], "back\\slash.txt", "{bs}");
            assert!(bs.get("projectPath").is_none(), "{bs}");
        }
        assert_eq!(
            fs::read_to_string(
                api_dir.join(
                    find_entry(&sub_diff, "packages/api/packages/api/src/lib.rs")["sessionPath"]
                        .as_str()
                        .expect("nested sessionPath")
                )
            )
            .expect("read nested"),
            "pub fn nested_api_v2() {}\n"
        );
        assert_eq!(
            fs::read_to_string(
                api_dir.join(
                    find_entry(&sub_diff, "packages/api/src/lib.rs")["sessionPath"]
                        .as_str()
                        .expect("tracked sessionPath")
                )
            )
            .expect("read tracked"),
            "pub fn real_api_v2() {}\n"
        );

        let wt_status = call(
            Method::GET,
            &format!("/api/sessions/{}/git/status", s_wt.id),
            b"",
        )
        .await;
        let wt_diff = call(
            Method::POST,
            &format!("/api/sessions/{}/diff", s_wt.id),
            br#"{"kind":"uncommitted"}"#,
        )
        .await;
        for resp in [&wt_status, &wt_diff] {
            let wt_tracked = find_entry(resp, "packages/api/src/lib.rs");
            assert_eq!(
                wt_tracked["sessionPath"], "packages/api/src/lib.rs",
                "{wt_tracked}"
            );
            assert!(wt_tracked.get("projectPath").is_none(), "{wt_tracked}");

            let wt_new = find_entry(resp, "wt_new.txt");
            assert_eq!(wt_new["sessionPath"], "wt_new.txt", "{wt_new}");
            assert!(wt_new.get("projectPath").is_none(), "{wt_new}");
        }

        let root_diff = call(
            Method::POST,
            &format!("/api/sessions/{}/diff", s_root.id),
            br#"{"kind":"uncommitted"}"#,
        )
        .await;
        let root_readme = find_entry(&root_diff, "README.md");
        assert_eq!(root_readme["sessionPath"], "README.md", "{root_readme}");
        assert_eq!(root_readme["projectPath"], "README.md", "{root_readme}");

        let turn_root = db
            .append_session_turn_message(
                &s_root.id,
                "messages",
                &json!({ "text": "hist root" }),
                TurnOrigin::Owner,
            )
            .expect("turn root");
        let turn_sub = db
            .append_session_turn_message(
                &s_sub.id,
                "messages",
                &json!({ "text": "hist sub" }),
                TurnOrigin::Owner,
            )
            .expect("turn sub");
        let insert_ev = |id: &str, sid: &str, tid: &str, thr: &str, files: Value| {
            let data = json!({
                "kind": "assistant_message",
                "text": "edited",
                "fileEvidence": { "truncated": false, "files": files }
            });
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO items (id, session_id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, 99, 'assistant_message', 'completed', ?5, '2026-12-30T00:00:00Z', '2026-12-30T00:00:00Z')",
                    af_desk_db::rusqlite::params![id, sid, thr, tid, serde_json::to_string(&data).expect("json")],
                )?;
                Ok(())
            })
            .expect("insert item");
        };
        insert_ev(
            "ev-root",
            &s_root.id,
            turn_root["turnId"].as_str().expect("tid"),
            turn_root["threadId"].as_str().expect("thr"),
            json!([
                { "state": "applied", "action": "edit", "path": "README.md", "patch": "@@ -1 +1 @@\n-a\n+b\n" }
            ]),
        );
        insert_ev(
            "ev-sub",
            &s_sub.id,
            turn_sub["turnId"].as_str().expect("tid"),
            turn_sub["threadId"].as_str().expect("thr"),
            json!([
                { "state": "applied", "action": "edit", "path": "packages/api/src/lib.rs", "patch": "@@ -1 +1 @@\n-a\n+b\n" },
                { "state": "applied", "action": "edit", "path": api_dir.join("src/lib.rs").to_string_lossy(), "patch": "@@ -1 +1 @@\n-a\n+b\n" }
            ]),
        );
        let hist_root = call(
            Method::POST,
            &format!("/api/sessions/{}/diff", s_root.id),
            br#"{"kind":"session"}"#,
        )
        .await;
        let hr_entry = find_entry(&hist_root, "README.md");
        assert_eq!(hr_entry["sessionPath"], "README.md", "{hr_entry}");
        assert_eq!(hr_entry["projectPath"], "README.md", "{hr_entry}");

        let hist_sub = call(
            Method::POST,
            &format!("/api/sessions/{}/diff", s_sub.id),
            br#"{"kind":"session"}"#,
        )
        .await;
        let hs_rel = find_entry(&hist_sub, "packages/api/src/lib.rs");
        assert!(hs_rel.get("sessionPath").is_none(), "{hs_rel}");
        assert!(hs_rel.get("projectPath").is_none(), "{hs_rel}");
        let hs_abs = find_entry(&hist_sub, &api_dir.join("src/lib.rs").to_string_lossy());
        assert_eq!(hs_abs["sessionPath"], "src/lib.rs", "{hs_abs}");
        assert_eq!(hs_abs["projectPath"], "src/lib.rs", "{hs_abs}");

        let _ = fs::remove_dir_all(&base);
    }
}
