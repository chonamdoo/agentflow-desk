use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use af_desk_db::migrate::DbError;

use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;
use crate::schedule::ParsedCron;

pub(super) mod personal;

fn decode_wf_id(raw: &str) -> Result<String, &'static str> {
    let dec =
        crate::auth::decode_uri_component_strict(raw.as_bytes()).map_err(|_| "Bad encoding")?;
    let t = dec.trim();
    if t.is_empty() || matches!(t, "." | "..") || t.contains(['/', '\\', '\0']) {
        return Err("Invalid workflow id");
    }
    Ok(t.to_string())
}

fn ro_err(ctx: &Batch3Context<'_>) -> Option<Response<Full<Bytes>>> {
    ctx.actor.starts_with("mobile:readonly").then(|| {
        ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only session cannot mutate.",
        )
    })
}

pub(crate) fn include_delegation_from_query(raw_query: Option<&str>) -> bool {
    let Some(raw) = raw_query else {
        return false;
    };
    raw.split('&').any(|pair| {
        let mut parts = pair.splitn(2, '=');
        matches!(parts.next(), Some("includeDelegation"))
            && matches!(parts.next(), Some("1" | "true"))
    })
}

fn strip_delegation_from_run_obj(val: &mut Value) {
    if let Some(obj) = val.as_object_mut() {
        obj.remove("delegation");
        obj.remove("verifiedStepIndexes");
    }
}

pub(crate) fn strip_delegation_fields(val: &mut Value, include_delegation: bool) {
    if include_delegation {
        return;
    }
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    if let Some(run) = obj.get_mut("workflowRun") {
        strip_delegation_from_run_obj(run);
    }
    if let Some(list) = obj.get_mut("workflows").and_then(Value::as_array_mut) {
        for item in list {
            strip_delegation_from_run_obj(item);
        }
    }
    if let Some(list) = obj.get_mut("items").and_then(Value::as_array_mut) {
        for item in list {
            strip_delegation_from_run_obj(item);
        }
    }
    if obj.contains_key("workflowRunId") {
        obj.remove("delegation");
        obj.remove("verifiedStepIndexes");
    }
}

async fn reply(
    ctx: &Batch3Context<'_>,
    st: StatusCode,
    notify: bool,
    res: Result<Value, DbError>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(mut p) => {
            strip_delegation_fields(&mut p, include_delegation_from_query(ctx.raw_query));
            if notify {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            json_response_opts(st, &p, ctx.csp_host, ctx.skip_csp)
        }
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

fn limit_mobile_links(ctx: &Batch3Context<'_>, body: &mut Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.insert(
            "denyLinkSteps".into(),
            Value::Bool(!crate::http_primitives::is_owner_approval_actor(ctx.actor)),
        );
    }
}

fn parse_def(ctx: &Batch3Context<'_>) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let mut body = ctx.parse_json()?;
    limit_mobile_links(ctx, &mut body);
    if let Some(tr) = body.get("trigger").and_then(Value::as_object)
        && tr.get("type").and_then(Value::as_str) == Some("schedule")
    {
        let cron = tr
            .get("cron")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if cron.is_empty() {
            return Err(Box::new(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_definition",
                "trigger.cron required",
            )));
        }
        if let Err(m) = ParsedCron::parse(cron) {
            return Err(Box::new(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_definition",
                &m,
            )));
        }
        if let Err((code, msg)) = crate::timezone::validate_local_timezone_value(tr.get("timezone"))
        {
            return Err(Box::new(ctx.err(StatusCode::BAD_REQUEST, code, &msg)));
        }
    }
    Ok(body)
}

fn wf_wrap(r: Result<Value, DbError>) -> Result<Value, DbError> {
    r.map(|w| json!({ "workflow": w }))
}

fn is_executable_delegate_af_request(def: &Value, body: &Value) -> bool {
    let has_delegate = def["definition"]["steps"]
        .as_array()
        .is_some_and(|steps| steps.iter().any(|s| s["kind"] == "delegate_af"));
    if !has_delegate {
        return false;
    }
    let Some(obj) = body.as_object() else {
        return false;
    };
    match obj.get("initialState") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) if !m.contains_key("botRunId") => {}
        _ => return false,
    }
    if obj
        .get("workflowRunId")
        .filter(|v| !v.is_null())
        .is_some_and(|v| !v.is_string())
    {
        return false;
    }
    let taint = match obj.get("taint").filter(|v| !v.is_null()) {
        None => 0,
        Some(v) => match v.as_i64().filter(|n| matches!(n, 0 | 1)) {
            Some(n) => n,
            None => return false,
        },
    };
    let req_c = match obj.get("authorityCeiling").filter(|v| !v.is_null()) {
        None => 3,
        Some(v) => match v.as_i64().filter(|n| (0..=3).contains(n)) {
            Some(n) => n,
            None => return false,
        },
    };
    taint == 0 && req_c > 1
}

pub async fn handle_bot_workflows_subroute(
    method: &Method,
    bot_id: &str,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = tail.strip_prefix("workflows")?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    if *method != Method::GET
        && let Some(r) = ro_err(ctx)
    {
        return Some(r);
    }
    let bid = bot_id.to_string();
    if rest.is_empty() {
        return match *method {
            Method::GET => {
                let r = run_db(ctx.db, move |db| db.list_bot_workflow_definitions(&bid)).await;
                Some(
                    reply(
                        ctx,
                        StatusCode::OK,
                        false,
                        r.map(|w| json!({ "botId": bot_id, "workflows": w, "items": w })),
                    )
                    .await,
                )
            }
            Method::POST => {
                let b = match parse_def(ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let r = run_db(ctx.db, move |db| {
                    db.create_bot_workflow_definition(&bid, &b)
                })
                .await;
                Some(reply(ctx, StatusCode::CREATED, true, wf_wrap(r)).await)
            }
            _ => None,
        };
    }
    let sub = &rest[1..];
    let is_run = sub.ends_with("/run") && *method == Method::POST;
    let raw_id = if is_run {
        sub.strip_suffix("/run")?
    } else {
        sub
    };
    if raw_id.is_empty() || raw_id.contains('/') {
        return None;
    }
    let wf_id = match decode_wf_id(raw_id) {
        Ok(id) => id,
        Err(m) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_id", m)),
    };
    if is_run {
        let host_mode = ctx.host_state.current_mode();
        let mut body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        limit_mobile_links(ctx, &mut body);
        if body["dryRun"] == Value::Bool(true) {
            let r = run_db(ctx.db, move |db| {
                db.dry_run_bot_workflow_definition(&bid, &wf_id)
            })
            .await;
            return Some(reply(ctx, StatusCode::OK, false, r).await);
        }
        let bid_stop = bid.clone();
        let data_dir_stop = ctx.data_dir.to_path_buf();
        let actor_grant_stop = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
        let provider_update_stop = std::sync::Arc::clone(&ctx.state.env.provider_update);
        let direct_api_stop = std::sync::Arc::clone(&ctx.state.bot.direct_api);
        let stop_check = run_db(ctx.db, move |db| {
            let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bid_stop);
            let probe_data = direct_api_stop.probe_snapshot(
                Some(db),
                Some(&data_dir_stop),
                Some(direct_api_stop.keystore()),
            );
            let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
            match crate::bot_chat_runner::direct_api_selection_gate_with_probe(
                db, &bid_stop, None, &probe,
            )? {
                crate::bot_chat_runner::BotSelectionGate::DirectApi(_) => {
                    return Err(crate::bot_chat_runner::direct_api_owner_only_error());
                }
                crate::bot_chat_runner::BotSelectionGate::InstalledConflict => {
                    return Err(crate::bot_chat_runner::binding_selection_conflict_error());
                }
                crate::bot_chat_runner::BotSelectionGate::Unavailable(capability, reason) => {
                    return Err(crate::bot_chat_runner::direct_api_unavailable_db_error(
                        capability, reason,
                    ));
                }
                crate::bot_chat_runner::BotSelectionGate::Unchanged => {}
            }
            let (req_provider, pref_model, pref_account) =
                crate::bot_chat_runner::resolve_bot_provider_target(db, &bid_stop)?;
            let settings_stop = af_desk_db::read_settings_json(&data_dir_stop);
            let wf_autonomy = crate::policy_shadow::autonomy_input_for_kind(
                crate::policy_shadow::ExecutionAutonomyKind::WorkflowStep,
                &settings_stop,
                actor_grant_stop,
                crate::policy_shadow::is_blackbox_model(
                    &settings_stop,
                    &req_provider,
                    pref_model.as_deref(),
                ),
            );
            match crate::policy_shadow::enforce_provider_policy(
                crate::policy_shadow::ProviderPolicyParams {
                    db,
                    data_dir: &data_dir_stop,
                    host_mode,
                    scope_paused: bot_paused,
                    project_paused: false,
                    requested_provider: &req_provider,
                    requested_model: pref_model.as_deref(),
                    requested_account: pref_account.as_deref(),
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                    autonomy: wf_autonomy,
                },
            ) {
                Ok(enforced) => {
                    if provider_update_stop
                        .is_provider_id_updating(&enforced.resolved_model.provider)
                    {
                        return Err(crate::provider_update::provider_update_in_progress_db_error());
                    }
                    Ok(Ok(()))
                }
                Err(reason) => Ok(Err(reason)),
            }
        })
        .await;
        if let Err(DbError::Conflict { code, .. }) = &stop_check
            && *code == crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE
        {
            return Some(
                crate::provider_update::provider_update_in_progress_response(
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
            );
        }
        if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
            return Some(stop_err.http_response(ctx.csp_host, ctx.skip_csp));
        }
        let (bot, workflow) = (bid.clone(), wf_id.clone());
        let def = match run_db(ctx.db, move |db| {
            db.get_validated_bot_workflow_definition(&bot, &workflow)
        })
        .await
        {
            Ok(def) => def,
            Err(e) => return Some(db_error_response(e, &ctx.as_batch1())),
        };
        let shadow_db = std::sync::Arc::clone(ctx.db);
        let shadow_bid = bid.clone();
        let shadow_wf_id = wf_id.clone();
        let shadow_data_dir = ctx.data_dir.to_path_buf();
        let shadow_host_mode = ctx.host_state.current_mode();
        crate::policy_shadow::spawn_shadow_task("workflow_step_start", move || {
            let Ok((req_provider, pref_model, pref_account, bot_paused)) =
                crate::policy_shadow::bot_requested_provider_target(&shadow_db, Some(&shadow_bid))
            else {
                return;
            };
            let actual_estop = shadow_db.is_estop_active().unwrap_or(false);
            let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                crate::policy_shadow::ProviderShadowParams {
                    db: &shadow_db,
                    data_dir: &shadow_data_dir,
                    host_mode: shadow_host_mode,
                    site: "workflow_step_start",
                    session_id: None,
                    ctx: crate::policy_shadow::ShadowContext {
                        bot_id: Some(shadow_bid),
                        project_id: None,
                        reference_id: Some(shadow_wf_id),
                    },
                    scope_paused: bot_paused,
                    project_paused: false,
                    requested_provider: &req_provider,
                    requested_model: pref_model.as_deref(),
                    requested_account: pref_account.as_deref(),
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_target: None,
                    requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                    shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                    parent_cap: af_protocol::policy::AutonomyLevel::Full,
                    grant: af_protocol::policy::ElevationGrant::Owner,
                    attended: false,
                    is_blackbox: false,
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: !actual_estop,
                        deny_reason: actual_estop.then(|| "estop_active".to_string()),
                        provider: Some(req_provider.clone()),
                        model: pref_model.clone(),
                        account: pref_account.clone(),
                        autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                        ask: Some(af_protocol::policy::ApprovalAskPolicy::Reject),
                    },
                },
            );
        });
        let delegation_available = matches!(
            crate::capability::capability_state(
                crate::capability::Capability::BotsWorkflowHandoffSteps,
                &crate::capability::ProbeCtx::default(),
            ),
            crate::capability::State::Available
        );
        if let Some(steps) = def["definition"]["steps"].as_array() {
            if steps.iter().any(|s| s["kind"] == "connector_read") {
                return Some(personal::execute(ctx, def, body).await);
            }
            if let Some(blocked_kind) = steps.iter().filter_map(|s| s["kind"].as_str()).find(|k| {
                !crate::features::af_cli::delegation::workflow_step_executable(
                    k,
                    delegation_available,
                )
            }) {
                return Some(ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "workflow_step_unavailable",
                    &format!("Workflow step kind `{blocked_kind}` is not available yet"),
                ));
            }
        }
        if def["definition"]["steps"]
            .as_array()
            .is_some_and(|steps| steps.iter().any(|step| step["kind"] == "bounded_repair"))
            && let crate::capability::State::Unavailable(reason) =
                crate::capability::capability_state(
                    crate::capability::Capability::BotsWorkflowBoundedRepair,
                    &crate::capability::ProbeCtx::default(),
                )
        {
            return Some(crate::capability::unavailable_response(
                crate::capability::Capability::BotsWorkflowBoundedRepair,
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if is_executable_delegate_af_request(&def, &body)
            && let crate::capability::State::Unavailable(reason) =
                crate::capability::capability_state(
                    crate::capability::Capability::BotsWorkflowHandoffSteps,
                    &crate::capability::ProbeCtx::default(),
                )
        {
            return Some(crate::capability::unavailable_response(
                crate::capability::Capability::BotsWorkflowHandoffSteps,
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let r = run_db(ctx.db, move |db| {
            db.start_bot_workflow_run_with_delegate_af(&bid, &wf_id, &body)
        })
        .await;
        if r.is_ok() {
            ctx.state.bot.workflow_notify.notify_one();
        }
        return Some(reply(ctx, StatusCode::CREATED, true, r).await);
    }
    let (notify, res) = match *method {
        Method::GET => (
            false,
            wf_wrap(
                run_db(ctx.db, move |db| {
                    db.get_bot_workflow_definition(&bid, &wf_id)
                })
                .await,
            ),
        ),
        Method::PATCH => {
            let b = match parse_def(ctx) {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            (
                true,
                wf_wrap(
                    run_db(ctx.db, move |db| {
                        db.update_bot_workflow_definition(&bid, &wf_id, &b)
                    })
                    .await,
                ),
            )
        }
        Method::DELETE => (
            true,
            run_db(ctx.db, move |db| {
                db.delete_bot_workflow_definition(&bid, &wf_id)
            })
            .await,
        ),
        _ => return None,
    };
    Some(reply(ctx, StatusCode::OK, notify, res).await)
}

fn parse_optional_generation(v: Option<&Value>) -> Result<Option<i64>, &'static str> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(val) => val
            .as_i64()
            .filter(|&g| g >= 1)
            .map(Some)
            .ok_or("Field `generation` must be a positive integer"),
    }
}

fn check_handoff_step_executable(
    kind: &str,
    delegation_available: bool,
) -> Result<(), (StatusCode, &'static str, String)> {
    if !crate::features::af_cli::delegation::workflow_step_executable(kind, delegation_available) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "workflow_step_unavailable",
            format!("Workflow step kind `{kind}` is not available yet"),
        ));
    }
    Ok(())
}

pub async fn handle_workflow_handoff_complete(
    run_id: &str,
    handoff_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(r) = ro_err(ctx) {
        return r;
    }
    let rid = match decode_wf_id(run_id) {
        Ok(id) => id,
        Err(m) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_handoff", m),
    };
    let hid = match decode_wf_id(handoff_id) {
        Ok(id) => id,
        Err(m) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_handoff", m),
    };
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let (Some(top_approved), Some(out_approved)) = (
        body.get("approved").and_then(Value::as_bool),
        body.get("output")
            .and_then(|v| v.get("approved"))
            .and_then(Value::as_bool),
    ) && top_approved != out_approved
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_workflow_handoff",
            "Conflicting `approved` values in request body",
        );
    }
    let top_gen = match parse_optional_generation(body.get("generation")) {
        Ok(v) => v,
        Err(m) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_handoff", m),
    };
    let out_gen =
        match parse_optional_generation(body.get("output").and_then(|v| v.get("generation"))) {
            Ok(v) => v,
            Err(m) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_handoff", m),
        };
    if let (Some(tg), Some(og)) = (top_gen, out_gen)
        && tg != og
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_workflow_handoff",
            "Conflicting `generation` values in request body",
        );
    }
    let has_forged_model_fields = {
        let top_obj = body.as_object();
        let out_obj = body.get("output").and_then(Value::as_object);
        let top_has_forged = top_obj.is_some_and(|m| {
            m.keys()
                .any(|k| matches!(k.as_str(), "result" | "summary" | "verdict" | "findings"))
        });
        let out_has_forged = out_obj.is_some_and(|m| {
            m.keys()
                .any(|k| !matches!(k.as_str(), "approved" | "generation"))
        });
        top_has_forged || out_has_forged
    };
    let mut out = body.get("output").cloned().unwrap_or(body);
    if out.get("approved").and_then(Value::as_bool).is_none() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_workflow_handoff",
            "Field `approved` (boolean) is required",
        );
    }
    if let Some(g) = top_gen
        && out_gen.is_none()
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("generation".into(), json!(g));
    }
    let host_mode_adv = ctx.host_state.current_mode();
    let rid_stop = rid.clone();
    let hid_stop = hid.clone();
    let data_dir_adv = ctx.data_dir.to_path_buf();
    let actor_grant_adv = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let provider_update_adv = std::sync::Arc::clone(&ctx.state.env.provider_update);
    let stop_check = run_db(ctx.db, move |db| {
        let bot_id = db.get_workflow_run_bot_id(&rid_stop).ok().flatten();
        let handoff_repo_id = db
            .list_workflow_steps(&rid_stop)?
            .get("handoffs")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find(|h| h.get("handoffId").and_then(Value::as_str) == Some(hid_stop.as_str()))
            })
            .and_then(|h| h.pointer("/goal/repoId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let project_paused = handoff_repo_id
            .as_deref()
            .is_some_and(|repo_id| crate::policy_shadow::is_project_scope_paused(db, repo_id));
        let settings_adv = af_desk_db::read_settings_json(&data_dir_adv);
        let (req_provider, pref_model, pref_account, bot_paused) =
            crate::policy_shadow::bot_requested_provider_target(db, bot_id.as_deref())?;
        let wf_autonomy = crate::policy_shadow::autonomy_input_for_kind(
            crate::policy_shadow::ExecutionAutonomyKind::WorkflowStep,
            &settings_adv,
            actor_grant_adv,
            crate::policy_shadow::is_blackbox_model(
                &settings_adv,
                &req_provider,
                pref_model.as_deref(),
            ),
        );
        match crate::policy_shadow::enforce_provider_policy(
            crate::policy_shadow::ProviderPolicyParams {
                db,
                data_dir: &data_dir_adv,
                host_mode: host_mode_adv,
                scope_paused: bot_paused,
                project_paused,
                requested_provider: &req_provider,
                requested_model: pref_model.as_deref(),
                requested_account: pref_account.as_deref(),
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                autonomy: wf_autonomy,
            },
        ) {
            Ok(enforced) => {
                if provider_update_adv.is_provider_id_updating(&enforced.resolved_model.provider) {
                    return Err(crate::provider_update::provider_update_in_progress_db_error());
                }
                Ok(Ok(()))
            }
            Err(reason) => Ok(Err(reason)),
        }
    })
    .await;
    if let Err(DbError::Conflict { code, .. }) = &stop_check
        && *code == crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE
    {
        return crate::provider_update::provider_update_in_progress_response(
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
        return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
    }
    let approved = out["approved"].as_bool().unwrap_or(false);
    let requested_generation = out.get("generation").and_then(Value::as_i64);
    let rid_lookup = rid.clone();
    let hid_lookup = hid.clone();
    let handoff_meta = run_db(ctx.db, move |db| {
        let trace = match db.list_workflow_steps(&rid_lookup) {
            Ok(v) => v,
            Err(DbError::NotFound { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let bot_id = trace
            .pointer("/workflowRun/botId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let handoff = trace
            .get("handoffs")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter().find(|h| {
                    h.get("handoffId").and_then(Value::as_str) == Some(hid_lookup.as_str())
                })
            });
        let Some(handoff) = handoff else {
            return Ok(None);
        };
        let kind = handoff
            .get("kind")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let generation = handoff.get("generation").and_then(Value::as_i64);
        let repo_id = handoff
            .pointer("/goal/repoId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let task_summary = handoff
            .pointer("/goal/taskSummary")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        Ok(Some((
            bot_id,
            kind,
            generation,
            repo_id,
            task_summary,
            handoff.pointer("/goal/send").is_some(),
        )))
    })
    .await;
    let handoff_meta = match handoff_meta {
        Ok(meta) => meta,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };
    let sending = handoff_meta.as_ref().is_some_and(|m| m.5);
    if sending && !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Owner approval required for sending",
        );
    }
    if let Some((bot_id_opt, Some(kind), handoff_gen_opt, repo_opt, task_opt, _)) = handoff_meta {
        if matches!(kind.as_str(), "ai" | "review") && has_forged_model_fields {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "workflow_model_result_forbidden",
                "External HTTP requests cannot submit or forge AI/review model execution results",
            );
        }
        if approved {
            let delegation_available = matches!(
                crate::capability::capability_state(
                    crate::capability::Capability::BotsWorkflowHandoffSteps,
                    &crate::capability::ProbeCtx::default(),
                ),
                crate::capability::State::Available
            );
            if let Err((st, code, msg)) = check_handoff_step_executable(&kind, delegation_available)
            {
                return ctx.err(st, code, &msg);
            }
            if kind == "ai" {
                return ctx.err(
                    StatusCode::FORBIDDEN,
                    "workflow_model_completion_forbidden",
                    "AI workflow steps can only be completed by the claimed internal WorkflowExecutor",
                );
            }
            if kind == "review" {
                let Some(bot_id) = bot_id_opt else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "workflow_state_conflict",
                        "Workflow run missing botId",
                    );
                };
                let Some(handoff_gen) = handoff_gen_opt else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "workflow_state_conflict",
                        "Workflow handoff missing generation",
                    );
                };
                let generation = requested_generation.unwrap_or(handoff_gen);
                let actor = ctx.actor.to_string();
                let rid_ap = rid.clone();
                let hid_ap = hid.clone();
                let res = run_db(ctx.db, move |db| {
                    crate::workflow_runtime::approve_review_handoff_for_execution(
                        db,
                        &bot_id,
                        &rid_ap,
                        &hid_ap,
                        generation,
                        &actor,
                        af_desk_db::write::now_millis(),
                    )
                })
                .await;
                if res.is_ok() {
                    ctx.state.bot.workflow_notify.notify_one();
                }
                return reply(ctx, StatusCode::OK, true, res).await;
            }
            if kind == "delegate_af" {
                let Some(bot_id) = bot_id_opt else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "workflow_state_conflict",
                        "Workflow run missing botId",
                    );
                };
                let Some(handoff_gen) = handoff_gen_opt else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "workflow_state_conflict",
                        "Workflow handoff missing generation",
                    );
                };
                let Some(repo_id) = repo_opt.filter(|s| !s.trim().is_empty()) else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "handoff_stale_step",
                        "Workflow handoff missing repoId",
                    );
                };
                let Some(task_summary) = task_opt.filter(|s| !s.trim().is_empty()) else {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "handoff_stale_step",
                        "Workflow handoff missing taskSummary",
                    );
                };
                let generation = requested_generation.unwrap_or(handoff_gen);
                let res =
                    crate::features::af_cli::delegation::approve_and_spawn_workflow_af_delegation(
                        ctx.db,
                        ctx.realtime,
                        ctx.data_dir,
                        crate::features::af_cli::delegation::WorkflowDelegationApproveRequest {
                            workflow_run_id: rid,
                            handoff_id: hid,
                            generation,
                            bot_id,
                            repo_id,
                            task_summary,
                            actor: ctx.actor.to_string(),
                        },
                        ctx.state.subscribe_shutdown(),
                    )
                    .await;
                return reply(ctx, StatusCode::OK, false, res).await;
            }
        }
    }
    let shadow_rid = rid.clone();
    let shadow_hid = hid.clone();
    let finish_rid = rid.clone();
    let completed = run_db(ctx.db, move |db| {
        let trace = db.complete_workflow_handoff_and_advance_with_delegate_af(&rid, &hid, &out)?;
        let send = if sending && approved {
            db.take_workflow_send(&rid, &hid)?
        } else {
            None
        };
        Ok((trace, send))
    })
    .await;
    let r = match completed {
        Ok((_, Some(send))) => {
            let lease = send.lease_id.clone();
            crate::personal_connections::actions::execute_workflow_send(ctx, send).await;
            run_db(ctx.db, move |db| {
                db.finish_workflow_send(&finish_rid, &lease)
            })
            .await
        }
        Ok((trace, None)) => Ok(trace),
        Err(e) => Err(e),
    };
    if r.is_ok() {
        let shadow_db = std::sync::Arc::clone(ctx.db);
        let shadow_data_dir = ctx.data_dir.to_path_buf();
        let shadow_host_mode = ctx.host_state.current_mode();
        crate::policy_shadow::spawn_shadow_task("workflow_step_advance", move || {
            let bot_id = shadow_db
                .get_workflow_run_bot_id(&shadow_rid)
                .ok()
                .flatten();
            let Ok((req_provider, pref_model, pref_account, bot_paused)) =
                crate::policy_shadow::bot_requested_provider_target(&shadow_db, bot_id.as_deref())
            else {
                return;
            };
            let actual_estop = shadow_db.is_estop_active().unwrap_or(false);
            let (handoff_project_id, project_paused) =
                match shadow_db.list_workflow_steps(&shadow_rid) {
                    Ok(trace) => {
                        let repo_id = trace
                            .get("handoffs")
                            .and_then(Value::as_array)
                            .and_then(|arr| {
                                arr.iter().find(|h| {
                                    h.get("handoffId").and_then(Value::as_str)
                                        == Some(shadow_hid.as_str())
                                })
                            })
                            .and_then(|h| h.pointer("/goal/repoId"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        let paused = repo_id.as_deref().is_some_and(|id| {
                            crate::policy_shadow::is_project_scope_paused(&shadow_db, id)
                        });
                        (repo_id, paused)
                    }
                    Err(_) => (None, true),
                };
            let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                crate::policy_shadow::ProviderShadowParams {
                    db: &shadow_db,
                    data_dir: &shadow_data_dir,
                    host_mode: shadow_host_mode,
                    site: "workflow_step_advance",
                    session_id: None,
                    ctx: crate::policy_shadow::ShadowContext {
                        bot_id,
                        project_id: handoff_project_id,
                        reference_id: Some(format!("{shadow_rid}:{shadow_hid}")),
                    },
                    scope_paused: bot_paused,
                    project_paused,
                    requested_provider: &req_provider,
                    requested_model: pref_model.as_deref(),
                    requested_account: pref_account.as_deref(),
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_target: None,
                    requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                    shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                    parent_cap: af_protocol::policy::AutonomyLevel::Full,
                    grant: af_protocol::policy::ElevationGrant::Owner,
                    attended: false,
                    is_blackbox: false,
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: !actual_estop,
                        deny_reason: actual_estop.then(|| "estop_active".to_string()),
                        provider: Some(req_provider.clone()),
                        model: pref_model.clone(),
                        account: pref_account.clone(),
                        autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                        ask: Some(af_protocol::policy::ApprovalAskPolicy::Reject),
                    },
                },
            );
        });
    }
    reply(ctx, StatusCode::OK, true, r).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_handoff_step_executable_rejects_unavailable_delegate_af() {
        let err = check_handoff_step_executable("delegate_af", false).expect_err("must reject");
        assert_eq!(err.0, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(err.1, "workflow_step_unavailable");
        assert!(check_handoff_step_executable("delegate_af", true).is_ok());
        assert!(check_handoff_step_executable("ai", true).is_ok());
        assert!(check_handoff_step_executable("review", true).is_ok());
    }
}
