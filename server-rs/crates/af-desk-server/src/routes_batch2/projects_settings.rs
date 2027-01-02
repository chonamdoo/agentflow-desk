use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::project_config::{diagnose_project_config, project_config_schema_summary};
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_protocol::policy::ConfigWriteRoot;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::features::af_cli::access;
use crate::features::read_api::registry::Registry;
use crate::providers::SupportedProvider;
use crate::routes_batch1::{db_error_response, resolve_contained_path, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const KNOWN_PROJECT_PATCH_KEYS: [&str; 15] = [
    "name",
    "pinned",
    "killSwitch",
    "noCommentPolicy",
    "agentCiEnv",
    "defaultBranch",
    "defaultProvider",
    "defaultModel",
    "defaultEffort",
    "defaultAccounts",
    "autonomy",
    "factoryLimits",
    "execution",
    "projectMode",
    "codeScopeGlobs",
];

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/projects" && *method == Method::POST {
        if let Some(refusal) = access::refuse_new_project(&ctx.as_af()).await {
            return Some(refusal);
        }
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if let Some(val) = body.get("autonomy") {
            if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the Nara owner can modify project autonomy settings.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let valid = val.is_null()
                || val
                    .as_str()
                    .is_some_and(|raw| af_desk_db::normalize_autonomy_level(Some(raw)).is_some());
            if !valid {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_autonomy",
                    "Field 'autonomy' must be 'read_only', 'supervised', 'auto', 'full', or null",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        }
        if let Some(resp) = validate_project_bool_fields(&body, ctx) {
            return Some(resp);
        }
        if let Some(resp) = validate_project_github_field(&body, ctx) {
            return Some(resp);
        }
        if (body.get("projectMode").is_some() || body.get("codeScopeGlobs").is_some())
            && !crate::oncall_repro::is_owner_approval_actor(ctx.actor)
        {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the Nara owner can modify project mode settings.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let mode_patch = match af_desk_db::models::parse_project_mode_patch(&body) {
            Ok(patch) => patch,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let initial_mode = mode_patch
            .project_mode
            .unwrap_or(af_desk_db::models::ProjectMode::Coding);
        if let Err(err) =
            af_desk_db::models::resolve_project_mode_value(initial_mode, None, &mode_patch, None)
        {
            return Some(db_error_response(err, &b1));
        }
        let has_source = body.get("source").is_some();
        let mut normalized = match prepare_create_project_body(&body, ctx.data_dir, ctx).await {
            Ok(v) => v,
            Err(resp) => return Some(*resp),
        };
        let mut detected_pre: Option<Value> = None;
        if let Some(proj_path) = normalized
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        {
            let det = detect_project_folder(&proj_path).await;
            if has_source && let Some(obj) = normalized.as_object_mut() {
                if !obj.contains_key("defaultBranch")
                    && let Some(branch) = det.get("defaultBranch").and_then(Value::as_str)
                {
                    obj.insert(
                        "defaultBranch".to_string(),
                        Value::String(branch.to_string()),
                    );
                }
                if let Some(gh) = det.get("github").filter(|v| !v.is_null()) {
                    let is_explicit_local =
                        obj.get("kind").and_then(Value::as_str) == Some("local");
                    if !is_explicit_local && !obj.contains_key("github") {
                        obj.insert("github".to_string(), gh.clone());
                    }
                    if !obj.contains_key("kind") {
                        obj.insert("kind".to_string(), Value::String("github".to_string()));
                    }
                }
            }
            detected_pre = Some(det);
        }
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            let (mut project, created) = db.create_project(&normalized)?;
            registry.public_id(&mut project.id);
            Ok((project, created))
        })
        .await;
        return Some(match res {
            Ok((project, created)) => {
                if created && let Some(ref srv) = ctx.server_state {
                    crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state).await;
                }
                let detected = match detected_pre {
                    Some(d) => d,
                    None => detect_project_folder(Path::new(&project.path)).await,
                };
                json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "project": project,
                        "created": created,
                        "detected": detected,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/projects/clone" && *method == Method::POST {
        if let Some(refusal) = access::refuse_new_project(&ctx.as_af()).await {
            return Some(refusal);
        }
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some(raw_url) = body
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Clone url is required",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let resolved_url = match resolve_git_clone_target(raw_url) {
            Ok(url) => url,
            Err(msg) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let target_dir = match resolve_clone_target_dir(&body, &resolved_url, ctx.data_dir) {
            Ok(dir) => dir,
            Err(msg) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        if let Err((status, code, msg)) =
            run_non_interactive_git_clone(&resolved_url, &target_dir).await
        {
            return Some(json_error_opts(
                status,
                code,
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return Some(json_response_opts(
            StatusCode::CREATED,
            &json!({ "path": target_dir.display().to_string() }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/projects/order" && *method == Method::PUT {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let mut ids: Vec<String> = body
            .get("projectIds")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            for id in &mut ids {
                registry.storage_id(id);
            }
            ids.retain(|id| scope.allows(Some(id), &registry));
            db.reorder_projects(&ids)?;
            let mut projects = Registry::load(db, false)?.projects;
            projects.retain(|project| scope.allows(Some(&project.id), &registry));
            Ok(projects)
        })
        .await;
        return Some(match res {
            Ok(projects) => json_response_opts(
                StatusCode::OK,
                &json!({ "projects": projects }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/projects/config-schema" {
        if matches!(*method, Method::GET | Method::HEAD) {
            let summary = project_config_schema_summary();
            return Some(json_response_opts(
                StatusCode::OK,
                &summary,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return None;
    }

    if let Some(rest) = path.strip_prefix("/projects/") {
        let mut parts = rest.splitn(2, '/');
        let mut id = parts.next().unwrap_or_default().to_string();
        if !id.is_empty() {
            let registry = match run_db(ctx.db, Registry::aliases).await {
                Ok(registry) => registry,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            registry.storage_id(&mut id);
            match (method, parts.next()) {
                (&Method::GET | &Method::HEAD, Some("config-diagnostics")) => {
                    let project = match run_db(ctx.db, move |db| db.get_project(&id)).await {
                        Ok(proj) => proj,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                    let mut project_id = project.id;
                    registry.public_id(&mut project_id);
                    let project_path = PathBuf::from(&project.path);
                    let diag = match tokio::task::spawn_blocking(move || {
                        diagnose_project_config(&project_path)
                    })
                    .await
                    {
                        Ok(d) => d,
                        Err(err) => {
                            return Some(json_error_opts(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "diagnostics_failed",
                                &err.to_string(),
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    };
                    let payload = json!({
                        "projectId": project_id,
                        "exists": diag.exists,
                        "path": diag.path,
                        "valid": diag.valid,
                        "errors": diag.errors,
                        "warnings": diag.warnings,
                        "config": diag.config,
                        "schema": project_config_schema_summary(),
                    });
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &payload,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                (&Method::PATCH, None) => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let Some(body_obj) = body.as_object() else {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "request body must be an object",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    };
                    if body.get("autonomyMode").is_some() || body.get("autonomy_mode").is_some() {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "use_autonomy_endpoint",
                            "Use PUT /api/projects/:id/autonomy to change Dark Factory autonomy mode",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    if body.get("tuning").is_some() {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "Use PUT /api/projects/:id/autonomy to change factory tuning",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    if body.get("limits").is_some() {
                        return Some(json_error_opts(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "Use factoryLimits on PATCH /api/projects/:id or limits on PUT /api/projects/:id/autonomy",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    for key in body_obj.keys() {
                        if !KNOWN_PROJECT_PATCH_KEYS.contains(&key.as_str()) {
                            return Some(json_error_opts(
                                StatusCode::BAD_REQUEST,
                                "invalid_request",
                                &format!("Unknown project setting key: {key}"),
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    }
                    if let Some(val) = body.get("autonomy") {
                        if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
                            return Some(json_error_opts(
                                StatusCode::FORBIDDEN,
                                "owner_required",
                                "Only the Nara owner can modify project autonomy settings.",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        let valid = val.is_null()
                            || val.as_str().is_some_and(|raw| {
                                af_desk_db::normalize_autonomy_level(Some(raw)).is_some()
                            });
                        if !valid {
                            return Some(json_error_opts(
                                StatusCode::BAD_REQUEST,
                                "invalid_autonomy",
                                "Field 'autonomy' must be 'read_only', 'supervised', 'auto', 'full', or null",
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                    }
                    if body.get("defaultAccounts").is_some()
                        && !crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                    {
                        return Some(json_error_opts(
                            StatusCode::FORBIDDEN,
                            "owner_required",
                            "Only the Nara owner can modify project default accounts.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    if (body.get("projectMode").is_some() || body.get("codeScopeGlobs").is_some())
                        && !crate::oncall_repro::is_owner_approval_actor(ctx.actor)
                    {
                        return Some(json_error_opts(
                            StatusCode::FORBIDDEN,
                            "owner_required",
                            "Only the Nara owner can modify project mode settings.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    if let Err(err) = af_desk_db::models::parse_project_mode_patch(&body) {
                        return Some(db_error_response(err, &b1));
                    }
                    if let Some(resp) = validate_project_bool_fields(&body, ctx) {
                        return Some(resp);
                    }
                    if let Err(err) = af_desk_db::write::parse_project_default_fields(&body) {
                        return Some(db_error_response(err, &b1));
                    }
                    if let Err((status, code, msg)) =
                        crate::factory::validate_factory_settings_write(
                            body.get("factoryLimits"),
                            None,
                        )
                    {
                        return Some(json_error_opts(
                            status,
                            code,
                            &msg,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    let limits_writer = crate::factory::limits_writer(
                        ctx.actor,
                        ctx.server_state
                            .as_ref()
                            .and_then(|state| state.factory_supervisor.as_deref()),
                    );
                    let audit_default_accounts = body.get("defaultAccounts").cloned();
                    let audit_actor = if crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
                        "owner"
                    } else {
                        "non_owner"
                    };
                    let set_kill_switch_true =
                        body.get("killSwitch").and_then(Value::as_bool) == Some(true);
                    let data_dir = ctx.data_dir.to_path_buf();
                    let res = run_db(ctx.db, move |db| {
                        let before_settings =
                            crate::skill_evaluation::snapshot_project_settings(&data_dir, db, &id);
                        let proj = db.update_project_as(&id, &body, limits_writer)?;
                        crate::skill_evaluation::notify_project_settings_changed(
                            &data_dir,
                            db,
                            &proj.id,
                            before_settings,
                        );
                        if let Some(Value::Object(ref map)) = audit_default_accounts {
                            for (provider, acc) in map {
                                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                                    actor_kind: audit_actor,
                                    device_id: None,
                                    provider,
                                    account_id: acc.as_str(),
                                    project_id: Some(&proj.id),
                                    session_id: None,
                                    action: "project_default_account_update",
                                    outcome: "allowed",
                                    reason_code: None,
                                    auth_generation: None,
                                });
                            }
                        }
                        Ok(proj)
                    })
                    .await;
                    if set_kill_switch_true
                        && res.is_ok()
                        && let Some(ref srv) = ctx.server_state
                    {
                        crate::completion_checks::abort_running_checks_if_stopped(
                            ctx.db,
                            &srv.batch3_state.session,
                        )
                        .await;
                        crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state)
                            .await;
                    }
                    return Some(match res {
                        Ok(mut proj) => {
                            registry.public_id(&mut proj.id);
                            json_response_opts(StatusCode::OK, &proj, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("refresh")) => {
                    let res = run_db(ctx.db, move |db| db.refresh_project_git(&id)).await;
                    return Some(match res {
                        Ok(mut proj) => {
                            crate::project_materials::invalidate_project_materials_cache(
                                Path::new(&proj.path),
                            );
                            registry.public_id(&mut proj.id);
                            json_response_opts(StatusCode::OK, &proj, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("disconnect-github")) => {
                    let res = run_db(ctx.db, move |db| db.disconnect_project_github(&id)).await;
                    if res.is_ok()
                        && let Some(ref srv) = ctx.server_state
                    {
                        crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state)
                            .await;
                    }
                    return Some(match res {
                        Ok(mut proj) => {
                            registry.public_id(&mut proj.id);
                            json_response_opts(StatusCode::OK, &proj, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::DELETE, None) => {
                    let pid_stop = id.clone();
                    let cleanup_state = ctx
                        .server_state
                        .as_ref()
                        .map(|srv| std::sync::Arc::clone(&srv.batch3_state));
                    let on_archived = ctx
                        .server_state
                        .as_ref()
                        .and_then(|srv| srv.factory_supervisor.clone())
                        .map(|sup| {
                            Box::new(move || {
                                sup.stop_project_task(&pid_stop);
                            }) as Box<dyn FnOnce() + Send>
                        });
                    let cleanup_arc = cleanup_state.map(|s| {
                        s as std::sync::Arc<
                            dyn crate::features::af_cli::context::ProjectArchiveCleanup,
                        >
                    });
                    let res = crate::features::af_cli::context::archive_project_and_cleanup(
                        ctx.db,
                        &id,
                        cleanup_arc,
                        on_archived,
                    )
                    .await;
                    return Some(match res {
                        Ok(()) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                _ => {}
            }
        }
    }

    if path == "/settings/feature-status" && *method == Method::GET {
        if let Some(resp) =
            feature_status_owner_guard(ctx.ingress_mode, ctx.actor, ctx.csp_host, ctx.skip_csp)
        {
            return Some(resp);
        }
        let settings = af_desk_db::read_settings_json(ctx.data_dir);
        let (lsp_runtime_disabled, lsp_policy_disabled) = match ctx.server_state.as_deref() {
            Some(srv) => (
                srv.lsp_manager.is_disabled(),
                srv.lsp_manager.is_policy_disabled(),
            ),
            None => (crate::lsp_manager::is_lsp_disabled(), false),
        };
        let payload = af_protocol::feature_discovery::FeatureStatusResponse {
            schema: af_protocol::feature_discovery::FEATURE_STATUS_SCHEMA,
            lsp_direct_download: crate::capability::misc::lsp_direct_download_status(
                Some(ctx.data_dir),
                Some(&settings),
                lsp_runtime_disabled,
                lsp_policy_disabled,
            ),
            claude_force_live_preflight:
                crate::capability::misc::claude_force_live_preflight_status(
                    Some(ctx.data_dir),
                    Some(&settings),
                ),
            claude_subscription_verification_required:
                crate::providers::claude_auth::is_claude_subscription_verification_required(
                    ctx.data_dir,
                    Some(&settings),
                ),
        };
        let mut resp = json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp);
        resp.headers_mut().insert(
            http::header::CACHE_CONTROL,
            http::HeaderValue::from_static("no-store"),
        );
        return Some(resp);
    }

    if path == "/settings/install-origin/recovery"
        && (*method == Method::GET || *method == Method::POST)
    {
        if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
            let mut resp = json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the Nara owner can inspect or confirm installation origin recovery.",
                ctx.csp_host,
                ctx.skip_csp,
            );
            resp.headers_mut().insert(
                http::header::CACHE_CONTROL,
                http::HeaderValue::from_static("no-store"),
            );
            return Some(resp);
        }
        let data_dir = ctx.data_dir.to_path_buf();
        if *method == Method::GET {
            let res = run_db(ctx.db, move |db| {
                db.inspect_install_origin_recovery(&data_dir)
            })
            .await;
            let mut resp = match res {
                Ok(inspection) => {
                    json_response_opts(StatusCode::OK, &inspection, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            };
            resp.headers_mut().insert(
                http::header::CACHE_CONTROL,
                http::HeaderValue::from_static("no-store"),
            );
            return Some(resp);
        }
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(crate::http_primitives::with_no_store(*r)),
        };
        let Some(body_obj) = body.as_object() else {
            return Some(crate::http_primitives::with_no_store(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected a JSON object.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if body_obj.get("confirm").and_then(Value::as_bool) != Some(true) {
            return Some(crate::http_primitives::with_no_store(json_error_opts(
                StatusCode::BAD_REQUEST,
                "confirmation_required",
                "Pass {\"confirm\": true} to confirm installation origin recovery.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        let expected_generation = match body_obj.get("expectedGeneration") {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) => match n.as_u64() {
                Some(generation) => Some(generation),
                None => {
                    return Some(crate::http_primitives::with_no_store(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "expectedGeneration must be a non-negative integer.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    )));
                }
            },
            Some(_) => {
                return Some(crate::http_primitives::with_no_store(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "expectedGeneration must be a non-negative integer.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        };
        let limit_resume_policy_lock = ctx
            .server_state
            .as_ref()
            .map(|srv| std::sync::Arc::clone(&srv.batch3_state.env.limit_resume_policy_lock))
            .or_else(|| ctx.state.limit_resume_policy_lock());
        let _limit_resume_policy_guard = match limit_resume_policy_lock.as_ref() {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let reply_style_enabled = ctx.state.personal.reply_style_state(ctx.db, ctx.state)
            == crate::capability::State::Available;
        let res = run_db(ctx.db, move |db| {
            db.confirm_install_origin_recovery_with_reply_style(
                &data_dir,
                expected_generation,
                reply_style_enabled,
            )
        })
        .await;
        let mut resp = match res {
            Ok(report) => {
                if let Some(ref srv) = ctx.server_state {
                    crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state).await;
                }
                json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        };
        resp.headers_mut().insert(
            http::header::CACHE_CONTROL,
            http::HeaderValue::from_static("no-store"),
        );
        return Some(resp);
    }

    if path == "/settings" && *method == Method::PATCH {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if !body.is_object() {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected a JSON object",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let persisted_settings_for_gate = af_desk_db::read_settings_json(ctx.data_dir);
        let changes_skill_trust = af_desk_db::settings::touches_project_skill_approvals(&body)
            || af_desk_db::settings::touches_skill_source_choices(&body)
            || af_desk_db::settings::touches_project_skill_approval_removal(
                &body,
                Some(&persisted_settings_for_gate),
            );
        let changes_reply_style = body.get("personalAssist").is_some();
        let is_local_desktop_owner = matches!(ctx.ingress_mode, crate::auth::IngressMode::Local)
            && ctx.actor.starts_with("desktop_owner:");
        let writer = if changes_reply_style || changes_skill_trust {
            if crate::personal_access::is_install_owner(ctx) {
                if is_local_desktop_owner {
                    af_desk_db::SettingsWriter::LocalOwner
                } else {
                    af_desk_db::SettingsWriter::OwnerApproval
                }
            } else {
                af_desk_db::SettingsWriter::Other
            }
        } else if is_local_desktop_owner {
            af_desk_db::SettingsWriter::LocalOwner
        } else if crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
            af_desk_db::SettingsWriter::OwnerApproval
        } else {
            af_desk_db::SettingsWriter::Other
        };
        let is_owner = writer != af_desk_db::SettingsWriter::Other;
        if changes_skill_trust && !is_owner {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the owner can approve project skills.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if changes_reply_style && !is_owner {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the installation owner can change reply style settings.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if changes_reply_style && body.as_object().is_some_and(|fields| fields.len() != 1) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_settings_patch",
                "Change reply style separately.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let modifies_owner_provider_policy = match body.get("providers") {
            None => false,
            Some(Value::Object(p)) => {
                p.contains_key("agyReadOnlySandbox")
                    || p.contains_key("multiAccountLogin")
                    || p.contains_key("claudeForceLivePreflight")
                    || p.contains_key("allowlist")
                    || p.contains_key("defaultModels")
                    || p.contains_key("blackboxModels")
                    || p.contains_key("httpEndpointHosts")
                    || p.contains_key("cliAutoUpdate")
                    || af_desk_db::settings::patch_touches_owner_account_failover_opt_in(
                        &body,
                        Some(&persisted_settings_for_gate),
                    )
            }
            Some(_) => true,
        };
        let modifies_owner_registry_hosts = match body.get("mcp") {
            None => false,
            Some(Value::Object(mcp)) => mcp.contains_key("remoteRegistryHosts"),
            Some(_) => true,
        };
        let modifies_owner_mobile_policy = body.get("mobile").is_some();
        let modifies_owner_autonomy_policy = body.get("autonomy").is_some()
            || match body.get("projects") {
                None => false,
                Some(Value::Object(map)) => map.values().any(|entry| {
                    entry.is_null() || !entry.is_object() || entry.get("autonomy").is_some()
                }),
                Some(_) => true,
            };
        let modifies_owner_setup_state =
            body.get("setupCompleted").is_some() || body.get("setup").is_some();
        let modifies_owner_limit_resume_policy =
            af_desk_db::settings::patch_requests_limit_resume_auto_resume(&body)
                || body.get("sessions").is_some_and(|v| !v.is_object());
        if (modifies_owner_provider_policy
            || modifies_owner_registry_hosts
            || modifies_owner_mobile_policy
            || modifies_owner_autonomy_policy
            || modifies_owner_setup_state
            || modifies_owner_limit_resume_policy)
            && !crate::oncall_repro::is_owner_approval_actor(ctx.actor)
        {
            return Some(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the Nara owner can modify provider or autonomy policy settings.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if let Some(resp) = release_prerequisite_unmet_response_for(
            &body,
            is_owner,
            RELEASE_PREREQUISITES,
            ctx.csp_host,
            ctx.skip_csp,
        ) {
            return Some(resp);
        }
        if let Some(provider) = body
            .pointer("/utilityModel/provider")
            .and_then(Value::as_str)
            && let Err(rejection) = crate::utility_model::ensure_utility_provider_capable(
                &{
                    let mut settings = af_desk_db::read_settings_json(ctx.data_dir);
                    af_desk_db::write::merge_settings_value(&mut settings, &body);
                    settings
                },
                provider,
            )
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                rejection.code(),
                &rejection.to_string(),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if crate::providers::is_agy_read_only_patch_settings(ctx.data_dir, &body) {
            return Some(crate::providers::agy_read_only_unavailable_response(
                Some(ctx.data_dir),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let data_dir = ctx.data_dir.to_path_buf();
        let personal_state = std::sync::Arc::clone(ctx.state);
        let data_dir_for_write = data_dir.clone();
        let lsp_patch = body.get("lsp").cloned();
        let desktop_patch = body.get("desktop").is_some();
        let power_gate_for_write = desktop_patch
            .then(|| {
                ctx.server_state
                    .as_ref()
                    .map(|srv| std::sync::Arc::clone(&srv.power_gate))
                    .or_else(|| ctx.state.power_gate())
            })
            .flatten();
        let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
        let write_scope = scope.clone();
        let saves_usage = body.get("usage").is_some();
        let saves_budgets = body.pointer("/usage/budgets").is_some();
        let limit_resume_policy_lock = ctx
            .server_state
            .as_ref()
            .map(|srv| std::sync::Arc::clone(&srv.batch3_state.env.limit_resume_policy_lock))
            .or_else(|| ctx.state.limit_resume_policy_lock());
        let _limit_resume_policy_guard = match limit_resume_policy_lock.as_ref() {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let res = run_db(ctx.db, move |db| {
            let mut body = body;
            let aliases = write_scope.aliases_in(db)?;
            let _held = saves_budgets.then(crate::budget_store::one_save_at_a_time);
            crate::mobile_project_scope::check_settings_projects(&aliases, &write_scope, &body)?;
            let mut server_skill_pins: Option<std::collections::BTreeMap<String, Value>> = None;
            if let Some(projects) = body.get("projects").and_then(Value::as_object) {
                let touches_approvals =
                    af_desk_db::settings::touches_project_skill_approvals(&body);
                let base_for_pins = if touches_approvals {
                    Some(af_desk_db::settings::try_read_persisted_settings_json(
                        &data_dir_for_write,
                    )?)
                } else {
                    None
                };
                let approval_updates = if let Some(base) = base_for_pins.as_ref() {
                    af_desk_db::settings::validate_project_skill_approval_patch_against_base(
                        base, &body,
                    )?
                } else {
                    Vec::new()
                };
                let merged_for_pins = base_for_pins.map(|mut base| {
                    af_desk_db::write::merge_settings_value(&mut base, &body);
                    base
                });
                let mut captured_pins = std::collections::BTreeMap::new();
                for (pid, entry) in projects {
                    let Some(list) = entry.get(af_desk_db::settings::PROJECT_APPROVED_SKILLS_KEY)
                    else {
                        continue;
                    };
                    let project = db.get_project(pid)?;
                    if project.archived_at.is_some()
                        && list.as_array().is_none_or(|items| !items.is_empty())
                    {
                        return Err(af_desk_db::DbError::InvalidInput {
                            code: "invalid_settings_patch",
                            message: "Refresh the project skills and approve the current files."
                                .to_owned(),
                        });
                    }
                    let Some((_, next_version)) =
                        approval_updates.iter().find(|(key, _)| key == pid)
                    else {
                        return Err(af_desk_db::DbError::Conflict {
                            code: af_desk_db::settings::PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
                            message: format!(
                                "Refresh project skills for '{pid}' and retry with the current {}.",
                                af_desk_db::settings::PROJECT_APPROVED_SKILLS_VERSION_KEY
                            ),
                        });
                    };
                    let resolved_root = crate::session_runner::real_project_folder(&project.path)
                        .unwrap_or_else(|| PathBuf::from(&project.path));
                    match crate::agent_instructions::project_skill_trust::capture_approval_pins_with_settings(
                        merged_for_pins.as_ref(),
                        &project.id,
                        &resolved_root,
                        list,
                        *next_version,
                    ) {
                        Ok(Some(pin_value)) => {
                            captured_pins.insert(pid.clone(), pin_value);
                        }
                        Ok(None) => {}
                        Err(err) => {
                            use crate::agent_instructions::project_skill_trust::{
                                PatchValidationError, ProjectSkillExclusionKind,
                            };
                            let message = match err {
                                PatchValidationError::DirectoryLimitExceeded { source, limit } => {
                                    format!(
                                        "Project skill directory '{source}' exceeds the {limit}-item limit; reduce entries and refresh."
                                    )
                                }
                                PatchValidationError::Collision => {
                                    "Project skill names collide or are reserved; resolve conflicts and refresh."
                                        .to_owned()
                                }
                                PatchValidationError::Excluded(
                                    ProjectSkillExclusionKind::Security(reason),
                                ) => {
                                    format!(
                                        "Project skill cannot be approved due to security policy ({reason}); fix or remove the flagged file and retry."
                                    )
                                }
                                PatchValidationError::Excluded(
                                    ProjectSkillExclusionKind::Capacity(reason),
                                ) => {
                                    format!(
                                        "Project skill cannot be approved because a size or count limit was exceeded ({reason}); reduce files and retry."
                                    )
                                }
                                _ => "Refresh the project skills and approve the current files."
                                    .to_owned(),
                            };
                            return Err(af_desk_db::DbError::InvalidInput {
                                code: "invalid_settings_patch",
                                message,
                            });
                        }
                    }
                }
                if touches_approvals {
                    server_skill_pins = Some(captured_pins);
                }
            }
            if let Some(usage) = body.get_mut("usage") {
                crate::mobile_project_scope::keep_hidden_budgets(
                    &aliases,
                    &write_scope,
                    &af_desk_db::settings::read_usage_settings_json(&data_dir_for_write),
                    usage,
                );
            }
            let tracked_before =
                crate::skill_evaluation::snapshot_tracked_settings(&data_dir_for_write, db);
            let settings = crate::personal_access::change_owner_settings_with_project_skill_pins(
                db,
                &personal_state,
                &data_dir_for_write,
                &body,
                writer,
                server_skill_pins.as_ref(),
            )?;
            if let Some(pg) = power_gate_for_write {
                pg.sync_keep_awake_from_settings(&data_dir_for_write);
            }
            crate::skill_evaluation::notify_settings_changed(
                &data_dir_for_write,
                db,
                &tracked_before,
            );
            if saves_budgets {
                crate::budget_store::follow_settings_budgets(
                    &data_dir_for_write,
                    &settings["usage"]["budgets"],
                )?;
            }
            Ok(settings)
        })
        .await;
        return Some(match res {
            Ok(mut settings) => {
                let continues_after_restart =
                    af_desk_db::settings::read_continue_after_restart(&settings);
                ctx.state
                    .provider_update
                    .sync_auto_update_consent_from_settings(&data_dir, &settings, "owner");
                if lsp_patch.is_some()
                    && let Some(ref srv) = ctx.server_state
                {
                    srv.lsp_manager
                        .on_settings_patched(lsp_patch.as_ref())
                        .await;
                }
                if scope.is_restricted() {
                    let aliases = match run_db(ctx.db, Registry::aliases).await {
                        Ok(aliases) => aliases,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                    crate::mobile_project_scope::filter_settings_value(
                        &aliases,
                        &scope,
                        &mut settings,
                    );
                }
                if saves_usage {
                    crate::budget_alerts::check(ctx.db).await;
                }
                if !continues_after_restart
                    && let Err(err) = run_db(ctx.db, |db| {
                        db.close_all_restart_continues(
                            af_desk_db::restart_continue::RestartContinueReason::SettingOff,
                        )?;
                        let _ = db.close_all_bot_restart_continues(
                            af_desk_db::bot_restart_continue::BotRestartContinueReason::SettingOff,
                        )?;
                        Ok(())
                    })
                    .await
                {
                    return Some(db_error_response(err, &b1));
                }
                if let Some(ref srv) = ctx.server_state {
                    srv.batch3_state.limit_resume_notify.notify_one();
                    crate::completion_checks::abort_running_checks_if_stopped(
                        ctx.db,
                        &srv.batch3_state.session,
                    )
                    .await;
                    crate::event_hub::sync_db_events_and_notify(ctx.db, &srv.batch4_state).await;
                }
                json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/shutdown" && *method == Method::POST {
        let _ = parse_json_body_or_empty_obj(ctx.body, ctx);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/files" && *method == Method::PUT {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        return Some(write_config_file(&body, ctx).await);
    }

    if path == "/files/walkthrough" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let numstat = body.get("numstat").and_then(Value::as_str).unwrap_or("");
        let mut files = Vec::new();
        for line in numstat.lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() >= 3 {
                files.push(json!({
                    "path": cols[2],
                    "added": cols[0].parse::<i64>().unwrap_or(0),
                    "removed": cols[1].parse::<i64>().unwrap_or(0),
                }));
            }
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "files": files, "totalFiles": files.len() }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

fn feature_status_owner_guard(
    ingress_mode: &crate::auth::IngressMode,
    actor: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    let is_local_desktop_owner = matches!(ingress_mode, crate::auth::IngressMode::Local)
        && actor.starts_with("desktop_owner:");
    if is_local_desktop_owner {
        return None;
    }
    let mut resp = json_error_opts(
        StatusCode::FORBIDDEN,
        "owner_required",
        "Only the local desktop owner can read feature status.",
        csp_host,
        skip_csp,
    );
    resp.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    Some(resp)
}

#[derive(Clone, Copy)]
struct ReleasePrerequisites {
    multi_account_login: bool,
    approved_recall: bool,
}

const RELEASE_PREREQUISITES: ReleasePrerequisites = ReleasePrerequisites {
    multi_account_login: crate::capability::misc::MULTI_ACCOUNT_LOGIN_PREREQUISITES_VERIFIED,
    approved_recall: crate::capability::APPROVED_RECALL_PREREQUISITES_VERIFIED,
};

fn release_prerequisite_unmet_response_for(
    body: &Value,
    is_owner: bool,
    verified: ReleasePrerequisites,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    if !is_owner {
        return None;
    }
    let (_, name, _) = [
        (
            "/providers/multiAccountLogin",
            "providers.multiAccountLogin",
            verified.multi_account_login,
        ),
        (
            "/sessions/approvedRecall",
            "sessions.approvedRecall",
            verified.approved_recall,
        ),
    ]
    .into_iter()
    .find(|(pointer, _, verified)| {
        !verified && body.pointer(pointer).and_then(Value::as_bool) == Some(true)
    })?;
    Some(json_error_opts(
        StatusCode::CONFLICT,
        "release_prerequisite_unmet",
        &format!("Release prerequisites for {name} are not yet verified."),
        csp_host,
        skip_csp,
    ))
}

async fn write_config_file(body: &Value, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(root_kind) = body.get("root").and_then(Value::as_str) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing root field",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(rel_path) = body
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing path field",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(content) = body.get("content").and_then(Value::as_str) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing content field",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());

    let (base_dir, blocked, config_root): (PathBuf, &[&str], ConfigWriteRoot) =
        if root_kind == "project" {
            let Some(pid) = body
                .get("projectId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            else {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Missing projectId field",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            };
            let proj = match run_db(ctx.db, move |db| Registry::project(db, &pid)).await {
                Ok(p) => p,
                Err(err) => return db_error_response(err, &b1),
            };
            (PathBuf::from(proj.path), &[], ConfigWriteRoot::Project)
        } else if let Some((provider, cr)) = SupportedProvider::by_config_root(root_kind) {
            let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
            if !provider
                .descriptor()
                .allows_config_root_rel_path(&normalized_rel)
            {
                return json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden_file",
                    "Writing protected or credential files is not allowed",
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            if let Err(msg) = super::network_mobile_config::ensure_no_symlink_components_under(
                Path::new(&home),
                cr.dir,
            ) {
                return json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    &msg,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            (
                PathBuf::from(&home).join(cr.dir),
                cr.blocked_files,
                cr.write_root,
            )
        } else {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid root field",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };

    let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
    let file_name = Path::new(&normalized_rel)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let candidate_target = base_dir.join(&normalized_rel);
    if blocked.contains(&file_name)
        || crate::routes_batch1::system_fs::is_forbidden_provider_history_target(
            &base_dir,
            &normalized_rel,
            ctx.data_dir,
            &home,
            false,
        )
        || crate::policy_shadow::is_protected_config_write_target_for_policy(
            config_root,
            &base_dir,
            &normalized_rel,
            &candidate_target,
            ctx.data_dir,
            Some(&home),
        )
    {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            super::network_mobile_config::forbidden_config_message(
                &base_dir,
                root_kind == "project",
                "Writing protected or credential files is not allowed",
            ),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let resolved = match resolve_contained_path(&base_dir, &normalized_rel) {
        Ok(p) => p,
        Err((code, msg)) => {
            let status = if code == "invalid_path" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
        }
    };
    if let Err(msg) =
        super::network_mobile_config::ensure_no_symlink_components_under(&base_dir, &normalized_rel)
    {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            &msg,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Some(canon_base) = crate::routes_batch1::system_fs::resolve_path_for_guard(&base_dir)
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(canon_target) =
        crate::routes_batch1::system_fs::resolve_path_for_guard(&base_dir.join(&normalized_rel))
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if !canon_target.starts_with(&canon_base) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path escapes root directory",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let write_outcome = crate::agent_instructions::with_config_file_write_lock(&resolved, || {
        let expected_sha256 = body
            .get("expectedSha256")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let expected_baseline = if let Some(expected_sha) = expected_sha256 {
            match crate::agent_instructions::read_pinned_config_file(
                &base_dir,
                &normalized_rel,
                crate::agent_instructions::MAX_CONFIG_FILE_BYTES,
            ) {
                Ok(crate::agent_instructions::ConfigFileReadOutcome::File(loaded)) => {
                    let cur_sha = sha256_lower_hex(&loaded.bytes);
                    if !cur_sha.eq_ignore_ascii_case(expected_sha) {
                        return Err((
                            StatusCode::CONFLICT,
                            "file_conflict",
                            "File changed since it was read".to_string(),
                        ));
                    }
                    crate::agent_instructions::ExpectedConfigBaseline::MatchSnapshotAndSha {
                        snap: loaded.snap,
                        sha256: cur_sha,
                    }
                }
                Ok(crate::agent_instructions::ConfigFileReadOutcome::Missing) => {
                    let empty_sha = sha256_lower_hex(b"");
                    if !expected_sha.eq_ignore_ascii_case(&empty_sha) {
                        return Err((
                            StatusCode::CONFLICT,
                            "file_conflict",
                            "File changed since it was read".to_string(),
                        ));
                    }
                    crate::agent_instructions::ExpectedConfigBaseline::Missing
                }
                Err(err) => {
                    if err.code == "forbidden_file"
                        && fs::symlink_metadata(&resolved).is_ok_and(|m| m.is_dir())
                    {
                        return Err((
                            StatusCode::FORBIDDEN,
                            "file_unreadable",
                            "Cannot read file: target is a directory".to_string(),
                        ));
                    }
                    let code = if err.code == "file_changed" {
                        "file_conflict"
                    } else {
                        err.code
                    };
                    return Err((err.status, code, err.message));
                }
            }
        } else {
            crate::agent_instructions::ExpectedConfigBaseline::AnyNonSymlink
        };

        crate::agent_instructions::write_regular_file_atomic_checked(
            &base_dir,
            &normalized_rel,
            &resolved,
            content.as_bytes(),
            expected_baseline,
        )
        .map_err(|err| match err {
            crate::agent_instructions::ConfigWriteError::Conflict(msg) => {
                (StatusCode::CONFLICT, "file_conflict", msg)
            }
            crate::agent_instructions::ConfigWriteError::Forbidden(msg) => {
                (StatusCode::FORBIDDEN, "forbidden_file", msg)
            }
            crate::agent_instructions::ConfigWriteError::InvalidPath(msg) => {
                (StatusCode::BAD_REQUEST, "invalid_path", msg)
            }
            crate::agent_instructions::ConfigWriteError::Io(msg) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "write_failed", msg)
            }
        })
    });
    if let Err((status, code, msg)) = write_outcome {
        return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
    }
    if root_kind == "project" {
        crate::project_materials::invalidate_project_materials_cache(&base_dir);
    }
    let sha = sha256_lower_hex(content.as_bytes());
    json_response_opts(
        StatusCode::OK,
        &json!({
            "root": root_kind,
            "path": normalized_rel,
            "absolutePath": resolved.display().to_string(),
            "exists": true,
            "sha256": sha,
            "sizeBytes": content.len(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn validate_project_bool_fields(
    body: &Value,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    for (field, code) in [
        ("noCommentPolicy", "invalid_no_comment_policy"),
        ("agentCiEnv", "invalid_agent_ci_env"),
    ] {
        if let Some(val) = body.get(field)
            && !val.is_boolean()
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                code,
                &format!("Field '{field}' must be a boolean"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }
    None
}

fn validate_project_github_field(
    body: &Value,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let val = body.get("github")?;
    if val.is_null() {
        return None;
    }
    let valid = val.as_object().is_some_and(|map| {
        ["owner", "repo", "remoteUrl", "defaultBranch"]
            .iter()
            .all(|key| {
                map.get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            })
    });
    if valid {
        return None;
    }
    Some(json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "Field 'github' must be an object with non-empty owner, repo, remoteUrl, and defaultBranch strings",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn is_slug_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn parse_owner_repo_shorthand(value: &str) -> Option<(&str, &str)> {
    let (owner, repo) = value.split_once('/')?;
    if repo.contains('/') {
        return None;
    }
    let repo_clean = repo.strip_suffix(".git").unwrap_or(repo);
    if !is_slug_segment(owner)
        || !is_slug_segment(repo)
        || repo_clean.is_empty()
        || repo_clean == "."
        || repo_clean == ".."
    {
        return None;
    }
    Some((owner, repo_clean))
}

fn has_non_empty_repo_tail(rest: &str) -> bool {
    let trimmed = rest.trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or("");
    let repo_name = last.strip_suffix(".git").unwrap_or(last);
    !repo_name.is_empty() && repo_name != "." && repo_name != ".."
}

fn resolve_git_clone_target(raw: &str) -> Result<String, &'static str> {
    if raw.contains('\0') {
        return Err("Clone url must not contain NUL bytes");
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
        return Err("Clone url must be non-empty, have no whitespace, and not start with '-'");
    }
    if let Some((owner, repo_clean)) = parse_owner_repo_shorthand(trimmed) {
        return Ok(format!("https://github.com/{owner}/{repo_clean}.git"));
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("ssh://"))
        .or_else(|| lower.strip_prefix("file://"))
        && has_non_empty_repo_tail(rest)
    {
        return Ok(trimmed.to_string());
    }
    if let Some(after_at) = trimmed.strip_prefix("git@")
        && let Some((host, path)) = after_at.split_once(':')
        && !host.is_empty()
        && !host.contains('/')
        && has_non_empty_repo_tail(path)
    {
        return Ok(trimmed.to_string());
    }
    Err("Clone url must be https://, http://, ssh://, file://, git@host:path, or owner/repo")
}

pub(super) fn parse_optional_clone_path<'a>(
    body: &'a Value,
    key: &str,
) -> Result<Option<&'a str>, &'static str> {
    let Some(val) = body.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(raw) = val.as_str() else {
        return Err("Clone target path must be a string");
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.contains('\0') || trimmed.starts_with('-') {
        return Err("Clone target path is invalid");
    }
    Ok(Some(trimmed))
}

fn derive_repo_folder_name(resolved_url: &str) -> String {
    let trimmed = resolved_url.trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or("");
    let clean = last.strip_suffix(".git").unwrap_or(last);
    if clean.is_empty() || clean == "." || clean == ".." || clean.contains(['/', '\\', '\0']) {
        return new_uuid();
    }
    clean.to_string()
}

fn resolve_clone_target_dir(
    body: &Value,
    resolved_url: &str,
    data_dir: &Path,
) -> Result<PathBuf, &'static str> {
    if let Some(target) = parse_optional_clone_path(body, "targetDir")? {
        return Ok(PathBuf::from(target));
    }
    if let Some(path) = parse_optional_clone_path(body, "path")? {
        return Ok(PathBuf::from(path));
    }
    if let Some(parent) = parse_optional_clone_path(body, "parentDir")? {
        return Ok(PathBuf::from(parent).join(derive_repo_folder_name(resolved_url)));
    }
    Ok(data_dir
        .join("clones")
        .join(new_uuid())
        .join(derive_repo_folder_name(resolved_url)))
}

async fn run_non_interactive_git_clone(
    url: &str,
    target_dir: &Path,
) -> Result<(), (StatusCode, &'static str, String)> {
    if target_dir.exists() {
        return Ok(());
    }
    if let Some(parent) = target_dir.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut git_cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut git_cmd);
    git_cmd
        .env("CI", "true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .env_remove(crate::config::TOKEN_ENV_VAR);
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        git_cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    let out = git_cmd
        .args(["clone", "--", url, &target_dir.display().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await;
    match out {
        Ok(res) if res.status.success() => Ok(()),
        Ok(res) => {
            let stderr = String::from_utf8_lossy(&res.stderr).trim().to_string();
            let detail = if stderr.is_empty() {
                let stdout = String::from_utf8_lossy(&res.stdout).trim().to_string();
                if stdout.is_empty() {
                    "git clone failed".to_string()
                } else {
                    stdout
                }
            } else {
                stderr
            };
            Err((StatusCode::BAD_GATEWAY, "git_clone_failed", detail))
        }
        Err(err) => Err((StatusCode::BAD_GATEWAY, "git_clone_failed", err.to_string())),
    }
}

fn err_resp(
    ctx: &Batch2Context<'_>,
    status: StatusCode,
    code: &str,
    msg: &str,
) -> Box<Response<Full<Bytes>>> {
    Box::new(json_error_opts(
        status,
        code,
        msg,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

async fn prepare_create_project_body(
    body: &Value,
    data_dir: &Path,
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let Some(obj) = body.as_object() else {
        return Err(err_resp(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object",
        ));
    };
    let Some(source) = obj.get("source") else {
        return Ok(body.clone());
    };
    let Some(src_obj) = source.as_object() else {
        return Err(err_resp(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Project source must be an object",
        ));
    };
    let mut normalized = obj.clone();
    match src_obj.get("type").and_then(Value::as_str) {
        Some("local") => {
            let Some(path) = src_obj
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.contains('\0'))
            else {
                return Err(err_resp(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Project path is required",
                ));
            };
            normalized.insert("path".to_string(), Value::String(path.to_string()));
        }
        Some("clone") => {
            let raw_url = src_obj
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    err_resp(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Clone url is required",
                    )
                })?;
            let resolved_url = resolve_git_clone_target(raw_url)
                .map_err(|msg| err_resp(ctx, StatusCode::BAD_REQUEST, "invalid_request", msg))?;
            let target_dir = resolve_clone_target_dir(source, &resolved_url, data_dir)
                .map_err(|msg| err_resp(ctx, StatusCode::BAD_REQUEST, "invalid_request", msg))?;
            run_non_interactive_git_clone(&resolved_url, &target_dir)
                .await
                .map_err(|(st, code, msg)| err_resp(ctx, st, code, &msg))?;
            normalized.insert(
                "path".to_string(),
                Value::String(target_dir.display().to_string()),
            );
        }
        _ => {
            return Err(err_resp(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Project source type must be 'local' or 'clone'",
            ));
        }
    }
    Ok(Value::Object(normalized))
}

fn empty_project_detection() -> Value {
    json!({
        "isGitRepo": false,
        "gitRoot": Value::Null,
        "remoteUrl": Value::Null,
        "github": Value::Null,
        "defaultBranch": Value::Null,
        "currentBranch": Value::Null,
        "packageManager": Value::Null,
        "suggestedSetupCommands": [],
    })
}

const REMOTE_DEFAULT_BRANCH_TIMEOUT: Duration = Duration::from_secs(2);

async fn run_git_trim(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git_env::git_tokio_command();
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    let out = cmd
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn parse_ls_remote_symref_head(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("ref:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let ref_name = parts.next()?;
        let target = parts.next()?;
        if target == "HEAD"
            && let Some(branch) = ref_name.strip_prefix("refs/heads/")
            && !branch.is_empty()
        {
            return Some(branch.to_string());
        }
    }
    None
}

async fn git_ref_exists(dir: &Path, full_ref: &str) -> bool {
    run_git_trim(dir, &["rev-parse", "--verify", "--quiet", full_ref])
        .await
        .is_some()
}

async fn detect_default_branch(
    folder: &Path,
    has_origin_remote: bool,
    current_branch: Option<&str>,
    remote_timeout: Duration,
) -> Option<String> {
    if let Some(branch) = run_git_trim(
        folder,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    .and_then(|s| s.strip_prefix("origin/").map(ToString::to_string))
    {
        return Some(branch);
    }

    if has_origin_remote
        && let Ok(Some(raw)) = tokio::time::timeout(
            remote_timeout,
            run_git_trim(folder, &["ls-remote", "--symref", "origin", "HEAD"]),
        )
        .await
        && let Some(branch) = parse_ls_remote_symref_head(&raw)
    {
        return Some(branch);
    }

    for (full_ref, branch) in [
        ("refs/remotes/origin/main", "main"),
        ("refs/remotes/origin/master", "master"),
        ("refs/heads/main", "main"),
        ("refs/heads/master", "master"),
    ] {
        if git_ref_exists(folder, full_ref).await {
            return Some(branch.to_string());
        }
    }

    if let Some(local_default) = run_git_trim(
        folder,
        &["config", "--local", "--get", "init.defaultBranch"],
    )
    .await
    {
        return Some(local_default);
    }

    if let Some(branch) = current_branch {
        return Some(branch.to_string());
    }

    run_git_trim(folder, &["config", "--get", "init.defaultBranch"]).await
}

fn strip_remote_credentials(url: &str) -> String {
    af_desk_db::write::strip_remote_url_credentials(url)
}

fn parse_github_repo_from_remote(remote_url: &str, default_branch: Option<&str>) -> Option<Value> {
    let clean = strip_remote_credentials(remote_url.trim());
    let rest = clean
        .strip_prefix("https://github.com/")
        .or_else(|| clean.strip_prefix("http://github.com/"))
        .or_else(|| clean.strip_prefix("ssh://git@github.com/"))
        .or_else(|| clean.strip_prefix("git@github.com:"))?;
    let mut parts = rest.trim_end_matches('/').split('/');
    let owner = parts.next()?.trim();
    let repo_raw = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if !is_slug_segment(owner) || !is_slug_segment(repo) {
        return None;
    }
    let branch = default_branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");
    Some(json!({
        "owner": owner,
        "repo": repo,
        "remoteUrl": clean,
        "defaultBranch": branch,
    }))
}

fn detect_package_manager(root: &Path) -> (Option<&'static str>, Vec<&'static str>) {
    if root.join("pnpm-lock.yaml").is_file() {
        (Some("pnpm"), vec!["pnpm install"])
    } else if root.join("bun.lockb").is_file() || root.join("bun.lock").is_file() {
        (Some("bun"), vec!["bun install"])
    } else if root.join("yarn.lock").is_file() {
        (Some("yarn"), vec!["yarn install"])
    } else if root.join("package-lock.json").is_file() {
        (Some("npm"), vec!["npm ci"])
    } else {
        (None, Vec::new())
    }
}

async fn detect_project_folder(folder: &Path) -> Value {
    if !folder.is_dir() {
        return empty_project_detection();
    }
    let git_root = run_git_trim(folder, &["rev-parse", "--show-toplevel"]).await;
    let is_git_repo = git_root.is_some() || folder.join(".git").exists();
    let mut current_branch: Option<String> = None;
    let mut default_branch: Option<String> = None;
    let mut remote_url: Option<String> = None;
    let mut github: Option<Value> = None;
    if is_git_repo {
        current_branch = run_git_trim(folder, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .filter(|b| b != "HEAD");
        remote_url = run_git_trim(folder, &["remote", "get-url", "origin"])
            .await
            .map(|u| strip_remote_credentials(&u));
        default_branch = detect_default_branch(
            folder,
            remote_url.is_some(),
            current_branch.as_deref(),
            REMOTE_DEFAULT_BRANCH_TIMEOUT,
        )
        .await;
        if let Some(ref remote) = remote_url {
            github = parse_github_repo_from_remote(remote, default_branch.as_deref());
        }
    }
    let scan_root = git_root.as_deref().map(Path::new).unwrap_or(folder);
    let (pkg_mgr, setup_cmds) = detect_package_manager(scan_root);
    json!({
        "isGitRepo": is_git_repo,
        "gitRoot": git_root,
        "remoteUrl": remote_url,
        "github": github,
        "defaultBranch": default_branch,
        "currentBranch": current_branch,
        "packageManager": pkg_mgr,
        "suggestedSetupCommands": setup_cmds,
    })
}

#[cfg(test)]
mod tests {
    use super::{detect_default_branch, detect_project_folder, parse_ls_remote_symref_head};
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn git_sync(dir: &Path, args: &[&str]) {
        let out = crate::git_env::git_std_command()
            .current_dir(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn parses_ls_remote_symref_head_output() {
        assert_eq!(
            parse_ls_remote_symref_head("ref: refs/heads/main\tHEAD\nabc123\tHEAD\n"),
            Some("main".to_string())
        );
        assert_eq!(
            parse_ls_remote_symref_head("ref: refs/heads/release/2026  HEAD\n"),
            Some("release/2026".to_string())
        );
        assert_eq!(parse_ls_remote_symref_head("abc123\tHEAD\n"), None);
        assert_eq!(
            parse_ls_remote_symref_head("ref: refs/tags/v1\tHEAD\n"),
            None
        );
    }

    #[tokio::test]
    async fn detect_default_branch_uses_bounded_remote_when_origin_head_missing_and_falls_back_offline()
     {
        let root = std::env::temp_dir().join(format!(
            "af-detect-default-branch-{}-{}",
            std::process::id(),
            crate::routes_batch2::projects_settings::new_uuid()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let bare = root.join("origin.git");
        let work = root.join("work");
        let local_only = root.join("local_only");
        std::fs::create_dir_all(&bare).expect("mkdir bare");
        std::fs::create_dir_all(&work).expect("mkdir work");
        std::fs::create_dir_all(&local_only).expect("mkdir local_only");

        git_sync(&bare, &["init", "--bare", "-b", "trunk"]);
        git_sync(&work, &["init", "-b", "trunk"]);
        git_sync(&work, &["config", "user.email", "test@example.com"]);
        git_sync(&work, &["config", "user.name", "Test"]);
        std::fs::write(work.join("README.md"), "hi\n").expect("write readme");
        git_sync(&work, &["add", "README.md"]);
        git_sync(&work, &["commit", "-m", "init"]);
        git_sync(
            &work,
            &["remote", "add", "origin", bare.to_str().expect("bare path")],
        );
        git_sync(&work, &["push", "-u", "origin", "trunk"]);
        git_sync(&work, &["checkout", "-b", "feat/branch"]);

        let detected = detect_project_folder(&work).await;
        assert_eq!(detected["defaultBranch"], "trunk");
        assert_eq!(detected["currentBranch"], "feat/branch");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let slow_pack = root.join("slow-upload-pack.sh");
            std::fs::write(&slow_pack, "#!/bin/sh\nsleep 5\n").expect("write slow script");
            let mut perms = std::fs::metadata(&slow_pack).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&slow_pack, perms).expect("chmod");

            git_sync(
                &work,
                &[
                    "config",
                    "remote.origin.uploadpack",
                    slow_pack.to_str().expect("script path"),
                ],
            );
            git_sync(&work, &["update-ref", "refs/remotes/origin/master", "HEAD"]);

            let start = Instant::now();
            let fallback =
                detect_default_branch(&work, true, Some("feat/branch"), Duration::from_millis(80))
                    .await;
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "timeout must bound slow ls-remote"
            );
            assert_eq!(fallback.as_deref(), Some("master"));
        }

        git_sync(&local_only, &["init", "-b", "main"]);
        git_sync(&local_only, &["config", "user.email", "test@example.com"]);
        git_sync(&local_only, &["config", "user.name", "Test"]);
        std::fs::write(local_only.join("a.txt"), "1\n").expect("write");
        git_sync(&local_only, &["add", "a.txt"]);
        git_sync(&local_only, &["commit", "-m", "init"]);
        git_sync(&local_only, &["checkout", "-b", "topic/work"]);

        let local_det = detect_project_folder(&local_only).await;
        assert_eq!(local_det["defaultBranch"], "main");
        assert_eq!(local_det["currentBranch"], "topic/work");

        let custom_only = root.join("custom_only");
        std::fs::create_dir_all(&custom_only).expect("mkdir custom");
        git_sync(&custom_only, &["init", "-b", "develop"]);
        git_sync(&custom_only, &["config", "user.email", "test@example.com"]);
        git_sync(&custom_only, &["config", "user.name", "Test"]);
        git_sync(
            &custom_only,
            &["config", "--local", "init.defaultBranch", "stable"],
        );
        std::fs::write(custom_only.join("b.txt"), "2\n").expect("write");
        git_sync(&custom_only, &["add", "b.txt"]);
        git_sync(&custom_only, &["commit", "-m", "init"]);
        git_sync(&custom_only, &["checkout", "-b", "feat/x"]);
        let custom_det = detect_project_folder(&custom_only).await;
        assert_eq!(custom_det["defaultBranch"], "stable");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn release_prerequisite_gate_and_feature_status_owner_only() {
        use super::{
            RELEASE_PREREQUISITES, ReleasePrerequisites, feature_status_owner_guard,
            release_prerequisite_unmet_response_for,
        };
        use http::StatusCode;
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        let unmet = ReleasePrerequisites {
            multi_account_login: false,
            approved_recall: false,
        };
        let refusal = |body: Value, is_owner: bool, verified: ReleasePrerequisites| {
            release_prerequisite_unmet_response_for(&body, is_owner, verified, None, true)
        };
        for (parent, key) in [
            ("providers", "multiAccountLogin"),
            ("sessions", "approvedRecall"),
        ] {
            let blocked = refusal(json!({ parent: { key: true } }), true, unmet)
                .expect("must reject when prerequisite unmet");
            assert_eq!(blocked.status(), StatusCode::CONFLICT);
            let bytes = blocked
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes();
            let body: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(body["error"]["code"], "release_prerequisite_unmet");
            assert_eq!(
                body["error"]["message"],
                format!("Release prerequisites for {parent}.{key} are not yet verified.")
            );

            assert!(refusal(json!({ parent: { key: false } }), true, unmet).is_none());
            assert!(refusal(json!({ parent: { key: true } }), false, unmet).is_none());
            assert!(
                refusal(
                    json!({ parent: { key: true } }),
                    true,
                    RELEASE_PREREQUISITES
                )
                .is_none()
            );
        }

        assert!(
            feature_status_owner_guard(
                &crate::auth::IngressMode::Local,
                "desktop_owner:local",
                None,
                true,
            )
            .is_none()
        );
        for (actor, ingress) in [
            ("mobile:standard:dev-1", crate::auth::IngressMode::Local),
            ("mobile:readonly:dev-2", crate::auth::IngressMode::Local),
            (
                "ssh_attach:session-1",
                crate::auth::IngressMode::SshAttach { attach_port: 1234 },
            ),
            (
                "desktop_owner:remote",
                crate::auth::IngressMode::TailscaleServe {
                    host: "desk.tail.ts.net".to_string(),
                },
            ),
        ] {
            let resp = feature_status_owner_guard(&ingress, actor, None, true)
                .expect("non-local-owner must be rejected");
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "actor={actor}");
            assert_eq!(
                resp.headers()
                    .get(http::header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-store")
            );
            let bytes = resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes();
            let err_body: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(err_body["error"]["code"], "owner_required");
        }
    }

    #[tokio::test]
    async fn create_project_mode_fields_require_owner() {
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};
        use std::sync::Arc;

        let dir = std::env::temp_dir().join(format!(
            "af-proj-mode-owner-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = Arc::new(
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let state = Arc::new(crate::routes_batch2::Batch2State::default());
        let issued =
            state.issue_pair_code("localhost".into(), "test".into(), "mobile:standard".into());
        let phone = state
            .exchange_pair_code(crate::batch2_state::PairExchangeInput {
                code: issued.code,
                device_name: "phone".into(),
                platform: Some("ios".into()),
                requested_scope: None,
                env: Some(issued.environment_id),
                host: Some(issued.bound_host),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: None,
                requested_platforms: None,
            })
            .expect("pair");
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;

        for payload in [
            json!({ "name": "G", "path": dir, "projectMode": "general" }),
            json!({ "name": "M", "path": dir, "codeScopeGlobs": ["src/**"] }),
        ] {
            let body = payload.to_string();
            let ctx = crate::routes_batch2::Batch2Context {
                db: &db,
                state: &state,
                server_state: None,
                tailscale_serve: None,
                ssh_attach: None,
                ingress_mode: &ingress,
                attach_session: None,
                actor: "mobile:standard",
                origin: None,
                peer_ip: None,
                bearer_token: Some(&phone.session_token),
                tailscale_ingress_host: None,
                tailscale_authenticated: false,
                data_dir: &dir,
                host_state: &host_state,
                model_discovery: None,
                install_token: "",
                version: "test",
                port: 0,
                csp_host: None,
                skip_csp: true,
                raw_query: None,
                content_type: Some("application/json"),
                body: body.as_bytes(),
            };
            let resp = super::handle(&Method::POST, "/projects", &ctx)
                .await
                .expect("handled");
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{payload}");
            let bytes = resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes();
            let err_body: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(err_body["error"]["code"], "owner_required", "{payload}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
