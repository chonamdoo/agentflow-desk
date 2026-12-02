pub mod vision;

use std::path::Path;

use af_desk_db::factory::normalize_factory_autonomy_mode;
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::write::{GlobalFactoryCommand, now_iso};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::factory::vision::{read_project_vision, write_project_vision};
use crate::routes_batch1::{db_error_response, parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

struct GlobalFactoryFlags {
    enabled: bool,
    kill_switch: bool,
}

fn read_global_factory_flags(data_dir: &Path) -> Result<GlobalFactoryFlags, af_desk_db::DbError> {
    let settings = try_read_settings_json(data_dir)?;
    let factory = settings.get("factory");
    let enabled = factory
        .and_then(|f| f.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kill_switch = factory
        .and_then(|f| f.get("killSwitch"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(GlobalFactoryFlags {
        enabled,
        kill_switch,
    })
}

fn validate_project_stop_body(body: &Value) -> bool {
    body.as_object().is_some_and(|fields| {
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
    })
}

fn extract_vision_text(body: &Value) -> Option<&str> {
    body.as_str().or_else(|| {
        body.get("vision")
            .or_else(|| body.get("content"))
            .or_else(|| body.get("markdown"))
            .and_then(Value::as_str)
    })
}

fn vision_error_response(
    err: vision::VisionError,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let (status, code) = err.http_status_and_code();
    ctx.err(status, code, &err.to_string())
}

/// Handles Dark Factory global and project-scoped API routes.
pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);

    if path == "/factory/kill-switch" && *method == Method::GET {
        let dir = ctx.data_dir.to_path_buf();
        return Some(
            match run_db(ctx.db, move |db| db.global_factory_state(&dir)).await {
                Ok(state) => json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            },
        );
    }
    if path == "/factory/kill-switch" && *method == Method::POST {
        return Some(handle_global_kill_switch_post(ctx).await);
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
        (&Method::PUT, "autonomy") => Some(handle_project_autonomy_put(project_id, ctx).await),
        (&Method::POST, "kill-switch") => Some(handle_project_kill_switch_post(project_id, ctx).await),
        (&Method::POST, "factory/resume") => Some(handle_project_resume(project_id, ctx).await),
        (&Method::POST, "factory/tick") => {
            Some(handle_project_tick_or_scout(project_id, "tick", ctx).await)
        }
        (&Method::POST, "factory/scout") => {
            Some(handle_project_tick_or_scout(project_id, "scout", ctx).await)
        }
        (&Method::GET, "vision") => Some(handle_vision_get(project_id, ctx).await),
        (&Method::PUT, "vision") => Some(handle_vision_put(project_id, ctx).await),
        (&Method::POST, "factory/admit") => Some(handle_project_admit(project_id, ctx).await),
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

async fn handle_global_kill_switch_post(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(active) = body.get("active").and_then(Value::as_bool) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected boolean active",
        );
    };
    if let Some(mode) = body.get("mode") {
        match mode.as_str() {
            Some("drain") if active => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "drain_per_project",
                    "Only a project can drain",
                );
            }
            Some("now" | "drain") => {}
            _ => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Invalid kill-switch mode",
                );
            }
        }
    }
    let command = if active {
        GlobalFactoryCommand::Stop
    } else {
        let Some(expected) = body.get("expectedRevision") else {
            return ctx.err(
                StatusCode::CONFLICT,
                "factory_revision_required",
                "Read the global stop setting before releasing it",
            );
        };
        let Some(expected_revision) = expected.as_u64() else {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected an unsigned integer expectedRevision",
            );
        };
        GlobalFactoryCommand::Resume { expected_revision }
    };
    let dir = ctx.data_dir.to_path_buf();
    let result = run_db(ctx.db, move |db| {
        db.apply_global_factory_command(&dir, command)
    })
    .await;
    match result {
        Ok(state) => json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_project_autonomy_put(
    project_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let raw_mode = body
        .get("mode")
        .or_else(|| body.get("autonomyMode"))
        .and_then(Value::as_str);
    let Some(mode) = raw_mode.and_then(normalize_factory_autonomy_mode) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_autonomy_mode",
            "mode must be one of manual, assisted, software_factory, or dark_factory",
        );
    };
    let limits = body
        .get("limits")
        .or_else(|| body.get("factoryLimits"))
        .cloned();
    if let Some(ref lim) = limits
        && !lim.is_null()
        && !lim.is_object()
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "limits must be an object or null",
        );
    }

    let requires_autonomous_gate = matches!(mode, "software_factory" | "dark_factory");
    if requires_autonomous_gate {
        let flags = match read_global_factory_flags(ctx.data_dir) {
            Ok(flags) => flags,
            Err(err) => return db_error_response(err, &b1),
        };
        if !flags.enabled {
            return ctx.err(
                StatusCode::CONFLICT,
                "factory_disabled",
                "Dark Factory is disabled in global settings",
            );
        }
    }

    let pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return db_error_response(err, &b1),
    };

    if requires_autonomous_gate {
        match read_project_vision(Path::new(&project.path), &project.vision_path) {
            Ok(doc) if doc.exists && !doc.vision.trim().is_empty() => {}
            Ok(_) => {
                return ctx.err(
                    StatusCode::CONFLICT,
                    "vision_required",
                    "A non-empty VISION.md document is required before enabling software_factory or dark_factory mode",
                );
            }
            Err(err) => return vision_error_response(err, ctx),
        }
    }

    let res = run_db(ctx.db, move |db| {
        db.set_project_factory_mode(&project_id, mode, limits.as_ref())
    })
    .await;
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_project_kill_switch_post(
    project_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if !validate_project_stop_body(&body) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid project stop command",
        );
    }
    if body["mode"] == "drain" {
        return ctx.err(
            StatusCode::CONFLICT,
            "drain_unavailable",
            "This factory does not support draining",
        );
    }
    let res = run_db(ctx.db, move |db| db.set_project_kill_switch(&project_id, true)).await;
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_project_resume(
    project_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return db_error_response(err, &b1),
    };
    if !flags.enabled {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_disabled",
            "Dark Factory is disabled in global settings",
        );
    }
    if flags.kill_switch {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_global_kill_switch_active",
            "Release the global kill-switch before resuming a project factory",
        );
    }
    let res = run_db(ctx.db, move |db| db.set_project_kill_switch(&project_id, false)).await;
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_project_tick_or_scout(
    project_id: String,
    action: &'static str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return db_error_response(err, &b1),
    };
    if !flags.enabled {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_disabled",
            "Dark Factory is disabled in global settings",
        );
    }
    if flags.kill_switch {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_global_kill_switch_active",
            "Global factory kill-switch is active",
        );
    }
    let pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return db_error_response(err, &b1),
    };
    if project.kill_switch {
        return ctx.err(
            StatusCode::CONFLICT,
            "project_kill_switch_active",
            "Project kill-switch is active; resume the project factory first",
        );
    }
    if action == "scout" && project.autonomy_mode != "dark_factory" {
        return ctx.err(
            StatusCode::CONFLICT,
            "not_dark_factory_mode",
            "Scout requires project autonomy_mode to be dark_factory",
        );
    }
    if action == "tick"
        && !matches!(
            project.autonomy_mode.as_str(),
            "software_factory" | "dark_factory"
        )
    {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_loop_not_active",
            "Project must be in software_factory or dark_factory mode to run a factory tick",
        );
    }

    let mode = project.autonomy_mode.clone();
    let res = run_db(ctx.db, move |db| {
        let state = db.get_factory_project_state(&project_id)?;
        let queued_count = state
            .get("items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| item.get("stage").and_then(Value::as_str) == Some("queued"))
                    .count()
            })
            .unwrap_or(0);
        let now = now_iso();
        let loop_payload = json!({
            "mode": mode,
            "lastAction": action,
            "lastCheckedAt": now,
            "queuedCount": queued_count,
            "executed": false,
            "reason": "no_autonomous_worker_attached"
        });
        let updated = db.upsert_factory_loop_state(&project_id, "idle", &loop_payload)?;
        Ok(json!({
            "ok": true,
            "projectId": project_id,
            "state": updated["state"],
            "action": action,
            "executed": false,
            "queuedCount": queued_count,
            "reason": "no_autonomous_worker_attached",
            "loop": updated["loop"],
            "updatedAt": updated["updatedAt"]
        }))
    })
    .await;
    match res {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_project_admit(
    project_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return db_error_response(err, &b1),
    };
    if !flags.enabled {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_disabled",
            "Dark Factory is disabled in global settings",
        );
    }
    if flags.kill_switch {
        return ctx.err(
            StatusCode::CONFLICT,
            "factory_global_kill_switch_active",
            "Global factory kill-switch is active",
        );
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let pid_check = project_id.clone();
    let project_stopped = run_db(ctx.db, move |db| match db.get_project(&pid_check) {
        Ok(proj) => Ok(proj.kill_switch),
        Err(af_desk_db::DbError::NotFound { .. }) => Ok(false),
        Err(err) => Err(err),
    })
    .await;
    match project_stopped {
        Ok(true) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "project_kill_switch_active",
                "Project kill-switch is active; resume the project factory first",
            );
        }
        Ok(false) => {}
        Err(err) => return db_error_response(err, &b1),
    }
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
    match res {
        Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_vision_get(project_id: String, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return db_error_response(err, &b1),
    };
    match read_project_vision(Path::new(&project.path), &project.vision_path) {
        Ok(doc) => json_response_opts(
            StatusCode::OK,
            &json!({
                "projectId": project_id,
                "path": doc.path,
                "exists": doc.exists,
                "vision": doc.vision
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => vision_error_response(err, ctx),
    }
}

async fn handle_vision_put(project_id: String, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(content) = extract_vision_text(&body) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected vision string in request body",
        );
    };
    let override_path = match body.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Field 'path' must be a relative path string",
            );
        }
    };
    let pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return db_error_response(err, &b1),
    };
    let target_rel = override_path.unwrap_or(&project.vision_path);
    match write_project_vision(Path::new(&project.path), target_rel, content) {
        Ok(doc) => json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "projectId": project_id,
                "path": doc.path,
                "exists": doc.exists,
                "vision": doc.vision
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => vision_error_response(err, ctx),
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
