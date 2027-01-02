use std::io::Error;
use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::bot_workflows::{valid_id, valid_trigger, validate_skill_ids, validate_steps};
use af_desk_db::workflow_trials::{
    AdoptTrialInput, CreateTrialInput, RecordTrialExecutionInput, compute_canonical_sha256,
    trial_wall_cap,
};
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::batch1_context::db_error_response;
use crate::bot_chat_runner::BotChatRuntime;
use crate::capability::{Capability, Reason, unavailable_response};
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{is_owner_approval_actor, run_db};
use crate::mobile_project_scope::bot_in_scope;
use crate::policy_shadow::{is_bot_scope_paused, is_project_scope_paused};
use crate::routes_batch3::{Batch3Context, request_read_scope};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::stop_guard::{enforce_stop_policy, stop_deny_http_response};
use crate::workflow_runtime::model::TrialCaller;
use crate::workflow_trial::effects::TrialOverlayFs;
use crate::workflow_trial::fence::{
    check_acceptance_vacuous, default_locked_spec, locked_spec_wall_ms, skips_check,
    validate_locked_spec_and_steps,
};
use crate::workflow_trial::tools::build_tool_catalog;
use crate::workflow_trial::{ResultSet, TrialRunInput, assist, run_trial};

fn parse_trigger_profile_from_query(raw_query: Option<&str>) -> String {
    let Some(raw) = raw_query else {
        return "manual".into();
    };
    for pair in raw.split('&') {
        let mut parts = pair.splitn(2, '=');
        if parts.next() == Some("triggerProfile")
            && let Some(val) = parts.next()
            && matches!(val, "manual" | "schedule" | "event" | "watch")
        {
            return val.into();
        }
    }
    "manual".into()
}

fn decode_trial_id(raw: &str) -> Result<String, &'static str> {
    let dec =
        crate::auth::decode_uri_component_strict(raw.as_bytes()).map_err(|_| "Bad encoding")?;
    let trimmed = dec.trim();
    if trimmed.is_empty() || matches!(trimmed, "." | "..") || trimmed.contains(['/', '\\', '\0']) {
        return Err("Invalid trial id");
    }
    Ok(trimmed.to_string())
}

fn bot_autonomy_and_project(db: &DeskDb, bot_id: &str) -> Result<(i64, Option<String>), DbError> {
    let bot = db.get_bot(bot_id)?;
    let autonomy = bot
        .get("autonomyLevel")
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let project_id = bot
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((autonomy, project_id))
}

fn parse_optional_object_field(
    body: &Value,
    key: &str,
) -> Result<Option<Map<String, Value>>, &'static str> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(map.clone())),
        Some(_) => Err("field must be an object"),
    }
}

fn reject_reserved_initial_state(state: &Map<String, Value>) -> Result<(), &'static str> {
    if state.contains_key("botRunId") {
        return Err("initialState.botRunId is reserved");
    }
    Ok(())
}

fn workspace_root_for_bot(ctx: &Batch3Context<'_>, bot_id: &str) -> PathBuf {
    ctx.data_dir.join("bots").join(bot_id).join("workspace")
}

fn protected_dirs_for_ctx(ctx: &Batch3Context<'_>) -> Vec<String> {
    let home = std::env::var("HOME").ok();
    crate::policy_shadow::collect_protected_login_dirs_with_home(ctx.data_dir, home.as_deref())
}

async fn check_bot_scope_or_404(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let scope = request_read_scope(ctx);
    let bid = bot_id.to_string();
    let ok = run_db(ctx.db, move |db| {
        let aliases = Registry::aliases(db)?;
        bot_in_scope(db, &aliases, &scope, &bid)
    })
    .await;
    match ok {
        Ok(true) => Ok(()),
        Ok(false) => Err(Box::new(ctx.err(
            StatusCode::NOT_FOUND,
            "bot_not_found",
            "Bot not found",
        ))),
        Err(e) => Err(Box::new(db_error_response(e, &ctx.as_batch1()))),
    }
}

fn check_owner_for_write(ctx: &Batch3Context<'_>) -> Result<(), Box<Response<Full<Bytes>>>> {
    if !is_owner_approval_actor(ctx.actor) {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Workflow trial mutations are owner-only in v1.",
        )));
    }
    Ok(())
}

async fn check_stop_gate(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
    requested_project: Option<&str>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let host_mode = ctx.host_state.current_mode();
    let bid = bot_id.to_string();
    let req_pid = requested_project.map(str::to_string);
    let csp_host = ctx.csp_host;
    let skip_csp = ctx.skip_csp;
    let res = run_db(ctx.db, move |db| {
        let bot_project = match db.get_bot(&bid) {
            Ok(bot) => bot
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            Err(DbError::NotFound { .. }) => None,
            Err(e) => return Err(e),
        };
        let bot_paused = is_bot_scope_paused(db, &bid);
        let proj_paused = bot_project
            .as_deref()
            .is_some_and(|p| is_project_scope_paused(db, p))
            || req_pid
                .as_deref()
                .is_some_and(|p| is_project_scope_paused(db, p));
        Ok(enforce_stop_policy(db, host_mode, bot_paused, proj_paused))
    })
    .await;
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(reason)) => Err(Box::new(stop_deny_http_response(
            reason, csp_host, skip_csp,
        ))),
        Err(e) => Err(Box::new(db_error_response(e, &ctx.as_batch1()))),
    }
}

fn redact_trial_for_mobile(mut payload: Value) -> Value {
    if let Some(trial) = payload.get_mut("trial").and_then(Value::as_object_mut) {
        trial.remove("draftDefinition");
        trial.remove("lockedSpec");
        trial.remove("tools");
        if let Some(receipt) = trial
            .get_mut("verifiedTrialReceipt")
            .and_then(Value::as_object_mut)
        {
            receipt.remove("botPolicyPins");
        }
        if let Some(steps) = trial.get_mut("steps").and_then(Value::as_array_mut) {
            for step in steps {
                if let Some(obj) = step.as_object_mut() {
                    obj.remove("output");
                }
            }
        }
        if let Some(attempts) = trial.get_mut("attempts").and_then(Value::as_array_mut) {
            for att in attempts {
                if let Some(obj) = att.as_object_mut() {
                    obj.remove("steps");
                    obj.remove("observation");
                    obj.remove("acceptance");
                    obj.remove("evidence");
                }
            }
        }
    }
    payload
}

async fn reply_json(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    notify: bool,
    body: Value,
) -> Response<Full<Bytes>> {
    if notify {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    json_response_opts(status, &body, ctx.csp_host, ctx.skip_csp)
}

async fn spawn_and_await_trial_execution(
    ctx: &Batch3Context<'_>,
    canonical_bot_id: String,
    trial_id: String,
    generation: i64,
    trigger_profile: String,
    draft_def: Value,
    locked_spec: Value,
    initial_state: Map<String, Value>,
    stubs: Map<String, Value>,
    workspace_root: PathBuf,
    protected_login_dirs: Vec<String>,
    plan: Option<assist::Plan>,
) -> Result<Value, DbError> {
    let db = Arc::clone(ctx.db);
    let realtime = Arc::clone(ctx.realtime);
    let mut caller = TrialCaller {
        attempt: 1,
        role: if plan.is_some() {
            "proposal"
        } else {
            "visible"
        },
        enabled: plan.as_ref().map(|_| assist::enabled as fn() -> bool),
        runtime: BotChatRuntime {
            db: Arc::clone(ctx.db),
            state: Arc::clone(&ctx.state.bot),
            realtime: Arc::clone(ctx.realtime),
            data_dir: ctx.data_dir.to_path_buf(),
        },
        owner: canonical_bot_id.clone(),
        id: trial_id.clone(),
        generation,
    };
    let handle = tokio::spawn(async move {
        let exec_res = tokio::task::spawn_blocking(move || {
            let input = TrialRunInput {
                workspace_root: Some(workspace_root),
                protected_login_dirs,
                definition: draft_def,
                locked_spec,
                initial_state,
                stubs,
            };
            match plan {
                Some(plan) => assist::execute(input, &mut caller, plan),
                None => ResultSet {
                    history: Vec::new(),
                    attempt: 1,
                    steps: input.definition["steps"].clone(),
                    output: run_trial(input, &caller, None),
                },
            }
        })
        .await;
        let db_for_write = Arc::clone(&db);
        let result = match exec_res {
            Ok(batch) => {
                let output = batch.output;
                let record_input = RecordTrialExecutionInput {
                    history: batch.history,
                    bot_id: canonical_bot_id.clone(),
                    trial_id: trial_id.clone(),
                    expected_generation: generation,
                    attempt: batch.attempt,
                    input_role: "visible".into(),
                    steps_json: batch.steps,
                    behavior_sha256: output.behavior_sha256,
                    attempt_status: output.attempt_status,
                    final_status: output.final_status,
                    reason_code: output.reason_code,
                    observation_json: output.observation_json,
                    evidence_json: json!([]),
                    acceptance_json: output.acceptance_results,
                    step_records: output.step_records,
                    virtual_effects: output.virtual_effects,
                    elapsed_ms: output.elapsed_ms,
                    receipt_verdict: output.receipt_verdict,
                    evidence_counts: output.evidence_counts,
                    started_at: output.started_at,
                    ended_at: output.ended_at,
                };
                let b_live = canonical_bot_id.clone();
                let trig_live = trigger_profile.clone();
                let recorded = run_db(&db_for_write, move |d| {
                    let (_, live_epoch) = d.get_workflow_trial_policy_epoch(&b_live)?;
                    let (autonomy, project_id) = bot_autonomy_and_project(d, &b_live)?;
                    let (_, live_tools_sha) = build_tool_catalog(
                        &b_live,
                        project_id.as_deref(),
                        &trig_live,
                        live_epoch,
                        autonomy,
                    );
                    d.record_workflow_trial_execution(&record_input, &live_tools_sha)
                })
                .await;
                if recorded.is_err() {
                    let b = canonical_bot_id.clone();
                    let t = trial_id.clone();
                    let _ = run_db(&db_for_write, move |d| {
                        d.fail_active_workflow_trial(&b, &t, generation, "failed", "record_failed")
                    })
                    .await;
                }
                recorded
            }
            Err(_) => {
                let b = canonical_bot_id.clone();
                let t = trial_id.clone();
                let _ = run_db(&db_for_write, move |d| {
                    d.fail_active_workflow_trial(&b, &t, generation, "failed", "worker_panicked")
                })
                .await;
                Err(DbError::Io(Error::other("Trial worker panicked")))
            }
        };
        sync_db_events_and_notify(&db, &realtime).await;
        result
    });
    handle
        .await
        .map_err(|_| DbError::Io(Error::other("Trial task join failed")))?
}

pub async fn handle_bot_workflow_trials_subroute(
    method: &Method,
    bot_id: &str,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = tail.strip_prefix("workflow-trials")?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    if let Err(resp) = check_bot_scope_or_404(ctx, bot_id).await {
        return Some(*resp);
    }

    if rest == "/tools" && *method == Method::GET {
        if let Err(resp) = check_owner_for_write(ctx) {
            return Some(*resp);
        }
        let trigger_profile = parse_trigger_profile_from_query(ctx.raw_query);
        let bid = bot_id.to_string();
        let res = run_db(ctx.db, move |db| {
            let (canonical_bot_id, epoch) = db.get_workflow_trial_policy_epoch(&bid)?;
            let (autonomy, project_id) = bot_autonomy_and_project(db, &canonical_bot_id)?;
            let (catalog, _) = build_tool_catalog(
                &canonical_bot_id,
                project_id.as_deref(),
                &trigger_profile,
                epoch,
                autonomy,
            );
            Ok(catalog)
        })
        .await;
        return Some(match res {
            Ok(payload) => reply_json(ctx, StatusCode::OK, false, payload).await,
            Err(e) => db_error_response(e, &ctx.as_batch1()),
        });
    }

    if rest.is_empty() && *method == Method::POST {
        if let Err(resp) = check_owner_for_write(ctx) {
            return Some(*resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let requested_project = body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                body.pointer("/lockedSpec/scope/projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_string);
        if let Err(resp) = check_stop_gate(ctx, bot_id, requested_project.as_deref()).await {
            return Some(*resp);
        }
        return Some(handle_create_trial(bot_id, body, requested_project, ctx).await);
    }

    let sub = rest.strip_prefix('/')?;
    if sub.is_empty() {
        return None;
    }
    let parts: Vec<&str> = sub.split('/').collect();
    if parts.len() == 1 {
        let trial_id = match decode_trial_id(parts[0]) {
            Ok(id) => id,
            Err(m) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", m)),
        };
        return match *method {
            Method::GET => Some(handle_get_trial(bot_id, &trial_id, ctx).await),
            Method::DELETE => {
                if let Err(resp) = check_owner_for_write(ctx) {
                    return Some(*resp);
                }
                let bid = bot_id.to_string();
                let tid = trial_id.clone();
                let res = run_db(ctx.db, move |db| db.delete_workflow_trial(&bid, &tid)).await;
                Some(match res {
                    Ok(payload) => reply_json(ctx, StatusCode::OK, false, payload).await,
                    Err(e) => db_error_response(e, &ctx.as_batch1()),
                })
            }
            _ => None,
        };
    }

    if parts.len() == 2 && *method == Method::POST {
        if let Err(resp) = check_owner_for_write(ctx) {
            return Some(*resp);
        }
        let trial_id = match decode_trial_id(parts[0]) {
            Ok(id) => id,
            Err(m) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", m)),
        };
        return match parts[1] {
            "confirm" => Some(handle_confirm_trial(bot_id, &trial_id, ctx).await),
            "cancel" => Some(handle_cancel_trial(bot_id, &trial_id, ctx).await),
            "adopt" => Some(handle_adopt_trial(bot_id, &trial_id, ctx).await),
            _ => None,
        };
    }

    None
}

async fn handle_create_trial(
    bot_id: &str,
    body: Value,
    requested_project: Option<String>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let assisted = body.get("assist").is_some_and(|v| !v.is_null());
    if assisted && !assist::enabled() {
        return unavailable_response(
            Capability::BotsWorkflowTrialRepair,
            Reason::Disabled,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let request_id = match body
        .get("requestId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(r) => match valid_id(r, "requestId", 128, false) {
            Ok(id) => id,
            Err(_) => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_workflow_trial",
                    "Invalid requestId",
                );
            }
        },
        None => format!("req_{}", &uuid::Uuid::new_v4().simple().to_string()[..16]),
    };

    let trigger_profile = body
        .get("triggerProfile")
        .and_then(Value::as_str)
        .unwrap_or("manual")
        .to_string();
    if !matches!(
        trigger_profile.as_str(),
        "manual" | "schedule" | "event" | "watch"
    ) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_workflow_trial",
            "Invalid triggerProfile",
        );
    }

    let initial_state = match parse_optional_object_field(&body, "initialState") {
        Ok(Some(map)) => map,
        Ok(None) => Map::new(),
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg),
    };
    if let Err(msg) = reject_reserved_initial_state(&initial_state) {
        return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg);
    }
    let stubs = match parse_optional_object_field(&body, "stubs") {
        Ok(Some(map)) => map,
        Ok(None) => Map::new(),
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg),
    };

    let request = if assisted {
        match assist::Request::parse(&body, &initial_state) {
            Ok(req) => Some(req),
            Err(assist::Invalid::Expectation) => {
                return ctx.err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "invariant_violation",
                    "Require valid, distinct hidden expectations keyed by acceptance id",
                );
            }
            Err(assist::Invalid::Request) => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_workflow_trial",
                    "Require intent, locked acceptance and distinct hidden input",
                );
            }
        }
    } else {
        None
    };
    let request_base_locked = match body.get("baseLockedSpec") {
        None => None,
        Some(val) if val.is_object() => Some(val.clone()),
        Some(_) => {
            return json_error_opts(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invariant_violation",
                "baseLockedSpec must be an object",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let claimed_locked_sha = match body.get("lockedSpecSha256") {
        None => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            return json_error_opts(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invariant_violation",
                "lockedSpecSha256 must be a string",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let request_sha256 = compute_canonical_sha256(&body);
    let source = body.get("source").cloned().unwrap_or_else(|| json!({}));
    let source_kind = source
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("definition");

    let bid_lookup = bot_id.to_string();
    let source_clone = source.clone();
    let source_kind_owned = source_kind.to_string();
    let infer_trigger = source_kind == "workflow" && body.get("triggerProfile").is_none();

    let resolved = run_db(ctx.db, move |db| {
        let (canonical_bot_id, policy_epoch) = db.get_workflow_trial_policy_epoch(&bid_lookup)?;
        let (autonomy, bot_project) = bot_autonomy_and_project(db, &canonical_bot_id)?;
        if let (Some(req_p), Some(bot_p)) = (requested_project.as_deref(), bot_project.as_deref())
            && req_p != bot_p
        {
            return Err(DbError::NotFound {
                code: "bot_not_found",
                message: "Bot not found".into(),
            });
        }
        let effective_project = bot_project.or(requested_project);
        let (src_wf_id, src_ver, src_sha, draft_def, stored_steps) = match source_kind_owned
            .as_str()
        {
            "workflow" => {
                let wf_id = source_clone
                    .get("workflowId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_workflow_trial",
                        message: "source.workflowId required".into(),
                    })?;
                let existing = db.get_bot_workflow_definition(&canonical_bot_id, wf_id)?;
                let ver = existing.get("version").and_then(Value::as_i64);
                let sha = existing
                    .get("definitionSha256")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(exp_sha) = source_clone.get("expectedSha256").and_then(Value::as_str)
                    && sha.as_deref() != Some(exp_sha)
                {
                    return Err(DbError::Conflict {
                        code: "workflow_trial_changed",
                        message: "Source workflow SHA mismatch".into(),
                    });
                }
                let mut stored_def = existing["definition"].clone();
                let stored_steps = stored_def
                    .get("steps")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some(patch) = source_clone.get("definition").filter(|v| !v.is_null()) {
                    let fields = patch.as_object().ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_workflow_trial",
                        message: "source.definition must be an object".into(),
                    })?;
                    for field in ["steps", "trigger", "skillIds", "name", "description"] {
                        if let Some(value) = fields.get(field) {
                            stored_def[field] = value.clone();
                        }
                    }
                }
                (
                    Some(wf_id.to_string()),
                    ver,
                    sha,
                    stored_def,
                    Some(stored_steps),
                )
            }
            "definition" => {
                let steps = source_clone
                    .get("steps")
                    .or_else(|| source_clone.get("definition").and_then(|d| d.get("steps")))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let name = source_clone
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Trial Draft");
                let raw_trigger = source_clone
                    .get("trigger")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": trigger_profile }));
                let raw_skills = source_clone
                    .get("skillIds")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let def_val = json!({
                    "name": name,
                    "steps": steps,
                    "trigger": raw_trigger,
                    "skillIds": raw_skills,
                });
                (None, None, None, def_val, None)
            }
            _ => {
                return Err(DbError::InvalidInput {
                    code: "invalid_workflow_trial",
                    message: format!("Unsupported source.kind '{source_kind_owned}'"),
                });
            }
        };

        let norm_trigger = valid_trigger(
            draft_def
                .get("trigger")
                .unwrap_or(&json!({ "type": trigger_profile })),
        )?;
        let trigger_type = norm_trigger
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("manual");
        let trigger_profile = if infer_trigger {
            trigger_type.to_string()
        } else {
            trigger_profile
        };
        if trigger_type != trigger_profile {
            return Err(DbError::InvalidInput {
                code: "invalid_workflow_trial",
                message: "triggerProfile must match definition trigger.type".into(),
            });
        }
        let (catalog, tools_sha) = build_tool_catalog(
            &canonical_bot_id,
            effective_project.as_deref(),
            &trigger_profile,
            policy_epoch,
            autonomy,
        );

        let norm_skills = match draft_def.get("skillIds").filter(|v| !v.is_null()) {
            Some(v) => validate_skill_ids(v)?,
            None => Vec::new(),
        };
        let mut normalized_def = draft_def;
        if let Some(obj) = normalized_def.as_object_mut() {
            obj.insert("trigger".into(), norm_trigger);
            obj.insert("skillIds".into(), Value::Array(norm_skills));
        }

        Ok((
            canonical_bot_id,
            effective_project,
            catalog,
            tools_sha,
            src_wf_id,
            src_ver,
            src_sha,
            normalized_def,
            stored_steps,
            trigger_profile,
        ))
    })
    .await;

    let (
        canonical_bot_id,
        effective_project,
        catalog,
        tools_sha,
        src_wf_id,
        src_ver,
        src_sha,
        draft_def,
        stored_steps,
        trigger_profile,
    ) = match resolved {
        Ok(v) => v,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };

    let steps = draft_def
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if stored_steps.is_some() && skips_check(&steps) {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invariant_violation",
            "A branch cannot skip a workflow check",
        );
    }
    let drafting = request.as_ref().is_some_and(assist::Request::is_draft);
    let allow_empty_draft = drafting && steps.is_empty() && stored_steps.is_none();
    let wall_cap = request
        .as_ref()
        .map_or_else(|| trial_wall_cap(&steps), assist::Request::wall_cap);
    if !allow_empty_draft && let Err(e) = validate_steps(&steps) {
        return db_error_response(e, &ctx.as_batch1());
    }

    let stored_base_lock = stored_steps.as_deref().map(|saved| {
        let mut base = default_locked_spec(
            &steps,
            &trigger_profile,
            effective_project.as_deref(),
            Some(saved),
        );
        if let Some(req) = &request {
            req.set_base_limits(&mut base);
        }
        base
    });
    let locked_spec = body.get("lockedSpec").cloned().unwrap_or_else(|| {
        let mut lock =
            default_locked_spec(&steps, &trigger_profile, effective_project.as_deref(), None);
        if let Some(saved) = &stored_base_lock {
            lock["protectedSteps"] = saved["protectedSteps"].clone();
        }
        lock
    });
    let base_refs: Vec<_> = stored_base_lock
        .iter()
        .chain(request_base_locked.iter())
        .collect();
    let locked_spec_sha256 = match validate_locked_spec_and_steps(
        &steps,
        &locked_spec,
        claimed_locked_sha,
        &trigger_profile,
        effective_project.as_deref(),
        stored_steps.as_deref(),
        &base_refs,
        wall_cap,
        allow_empty_draft,
    ) {
        Ok(sha) => sha,
        Err(v) => {
            return json_error_opts(
                StatusCode::UNPROCESSABLE_ENTITY,
                v.code,
                &v.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let acceptance_arr: Vec<Value> = locked_spec
        .get("acceptance")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let empty_overlay = TrialOverlayFs::new(None, Vec::new());
    if check_acceptance_vacuous(&acceptance_arr, &initial_state, &empty_overlay) {
        return json_error_opts(
            StatusCode::UNPROCESSABLE_ENTITY,
            "acceptance_vacuous",
            "Acceptance conditions are already satisfied before running any step",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let run_immediately = body
        .get("runImmediately")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let plan = request.map(|request| assist::Plan {
        request,
        project: effective_project.clone(),
        stored: stored_steps,
        locked_sha: locked_spec_sha256.clone(),
        bases: base_refs.into_iter().cloned().collect(),
    });
    let wall_ms = if assisted {
        locked_spec["limits"]["wallMs"].as_i64().unwrap_or(wall_cap)
    } else {
        locked_spec_wall_ms(&locked_spec, &steps)
    };
    let create_input = CreateTrialInput {
        bot_id: canonical_bot_id.clone(),
        project_id: effective_project,
        request_id,
        request_sha256,
        source_workflow_id: src_wf_id,
        source_expected_version: src_ver,
        source_expected_sha256: src_sha,
        trigger_profile: trigger_profile.clone(),
        tools_json: catalog,
        tools_sha256: tools_sha,
        draft_definition_json: draft_def.clone(),
        initial_state_json: Value::Object(initial_state.clone()),
        stubs_json: Value::Object(stubs.clone()),
        locked_spec_json: locked_spec.clone(),
        locked_spec_sha256,
        wall_ms,
        start_immediately: run_immediately,
        requires_holdout: assisted,
    };

    let created = run_db(ctx.db, move |db| db.create_workflow_trial(&create_input)).await;
    let (detail, was_created) = match created {
        Ok(v) => v,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };

    if !was_created || !run_immediately {
        return reply_json(ctx, StatusCode::ACCEPTED, was_created, detail).await;
    }

    let trial_id = detail["trial"]["trialId"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let generation = detail["trial"]["generation"].as_i64().unwrap_or(1);
    let recorded = spawn_and_await_trial_execution(
        ctx,
        canonical_bot_id.clone(),
        trial_id,
        generation,
        trigger_profile,
        draft_def,
        locked_spec,
        initial_state,
        stubs,
        workspace_root_for_bot(ctx, &canonical_bot_id),
        protected_dirs_for_ctx(ctx),
        plan,
    )
    .await;
    match recorded {
        Ok(payload) => reply_json(ctx, StatusCode::ACCEPTED, false, payload).await,
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

async fn handle_get_trial(
    bot_id: &str,
    trial_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let scope = request_read_scope(ctx);
    let bid = bot_id.to_string();
    let tid = trial_id.to_string();
    let res = run_db(ctx.db, move |db| {
        let (canonical_bot_id, epoch) = db.get_workflow_trial_policy_epoch(&bid)?;
        let meta = db.get_workflow_trial_meta(&canonical_bot_id, &tid)?;
        if scope.is_restricted()
            && !scope.allows_or_projectless(meta.project_id.as_deref(), &Registry::aliases(db)?)
        {
            return Err(DbError::NotFound {
                code: "workflow_trial_not_found",
                message: "Workflow trial not found".into(),
            });
        }
        let (autonomy, project_id) = bot_autonomy_and_project(db, &canonical_bot_id)?;
        let effective_project = project_id.or(meta.project_id);
        let (_, exact_tools_sha) = build_tool_catalog(
            &canonical_bot_id,
            effective_project.as_deref(),
            &meta.trigger_profile,
            epoch,
            autonomy,
        );
        db.get_workflow_trial_detail(&canonical_bot_id, &tid, &exact_tools_sha)
    })
    .await;
    match res {
        Ok(payload) => {
            let final_body = if !is_owner_approval_actor(ctx.actor) {
                redact_trial_for_mobile(payload)
            } else {
                payload
            };
            reply_json(ctx, StatusCode::OK, false, final_body).await
        }
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

async fn handle_confirm_trial(
    bot_id: &str,
    trial_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let expected_revision = match body.get("expectedRevision").and_then(Value::as_i64) {
        Some(n) if n >= 1 => n,
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_trial",
                "expectedRevision required",
            );
        }
    };
    let locked_spec_sha256 = match body
        .get("lockedSpecSha256")
        .and_then(Value::as_str)
        .filter(|s| s.len() == 64)
    {
        Some(s) => s.to_string(),
        None => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_trial",
                "lockedSpecSha256 required",
            );
        }
    };
    let override_init = match parse_optional_object_field(&body, "initialState") {
        Ok(v) => v,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg),
    };
    if let Some(ref map) = override_init
        && let Err(msg) = reject_reserved_initial_state(map)
    {
        return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg);
    }
    let override_stubs = match parse_optional_object_field(&body, "stubs") {
        Ok(v) => v,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_workflow_trial", msg),
    };

    let bid_meta = bot_id.to_string();
    let tid_meta = trial_id.to_string();
    let pre = run_db(ctx.db, move |db| {
        let (canonical_bot_id, epoch) = db.get_workflow_trial_policy_epoch(&bid_meta)?;
        let meta = db.get_workflow_trial_meta(&canonical_bot_id, &tid_meta)?;
        let (autonomy, project_id) = bot_autonomy_and_project(db, &canonical_bot_id)?;
        let effective_project = project_id.or_else(|| meta.project_id.clone());
        let (_, live_tools_sha) = build_tool_catalog(
            &canonical_bot_id,
            effective_project.as_deref(),
            &meta.trigger_profile,
            epoch,
            autonomy,
        );
        Ok((meta, live_tools_sha))
    })
    .await;
    let (meta, live_tools_sha) = match pre {
        Ok(v) => v,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };

    if let Err(resp) = check_stop_gate(ctx, bot_id, meta.project_id.as_deref()).await {
        return *resp;
    }

    let effective_init = override_init.clone().unwrap_or(meta.initial_state);
    if let Some(spec) = meta.locked_spec.as_ref() {
        let acceptance_arr: Vec<Value> = spec
            .get("acceptance")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let empty_overlay = TrialOverlayFs::new(None, Vec::new());
        if check_acceptance_vacuous(&acceptance_arr, &effective_init, &empty_overlay) {
            return json_error_opts(
                StatusCode::UNPROCESSABLE_ENTITY,
                "acceptance_vacuous",
                "Acceptance conditions are already satisfied before running any step",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    }

    let bid = bot_id.to_string();
    let tid = trial_id.to_string();
    let sha = locked_spec_sha256.clone();
    let tools_sha_check = live_tools_sha.clone();
    let init_override_val = override_init.map(Value::Object);
    let stubs_override_val = override_stubs.map(Value::Object);
    let begun = run_db(ctx.db, move |db| {
        db.begin_workflow_trial_confirm(
            &bid,
            &tid,
            expected_revision,
            &sha,
            &tools_sha_check,
            init_override_val.as_ref(),
            stubs_override_val.as_ref(),
        )
    })
    .await;
    let ready = match begun {
        Ok(v) => v,
        Err(e) => return db_error_response(e, &ctx.as_batch1()),
    };
    let canonical_bot_id = ready.bot_id.clone();
    let recorded = spawn_and_await_trial_execution(
        ctx,
        canonical_bot_id.clone(),
        trial_id.to_string(),
        ready.generation,
        ready.trigger_profile,
        ready.draft_definition,
        ready.locked_spec,
        ready.initial_state,
        ready.stubs,
        workspace_root_for_bot(ctx, &canonical_bot_id),
        protected_dirs_for_ctx(ctx),
        None,
    )
    .await;
    match recorded {
        Ok(payload) => reply_json(ctx, StatusCode::ACCEPTED, false, payload).await,
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

async fn handle_cancel_trial(
    bot_id: &str,
    trial_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let bid = bot_id.to_string();
    let tid = trial_id.to_string();
    let res = run_db(ctx.db, move |db| {
        let (canonical_bot_id, epoch) = db.get_workflow_trial_policy_epoch(&bid)?;
        let meta = db.get_workflow_trial_meta(&canonical_bot_id, &tid)?;
        let (autonomy, project_id) = bot_autonomy_and_project(db, &canonical_bot_id)?;
        let effective_project = project_id.or(meta.project_id);
        let (_, live_tools_sha) = build_tool_catalog(
            &canonical_bot_id,
            effective_project.as_deref(),
            &meta.trigger_profile,
            epoch,
            autonomy,
        );
        db.cancel_workflow_trial(&canonical_bot_id, &tid, &live_tools_sha)
    })
    .await;
    match res {
        Ok(payload) => reply_json(ctx, StatusCode::OK, true, payload).await,
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}

async fn handle_adopt_trial(
    bot_id: &str,
    trial_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let expected_revision = match body.get("expectedRevision").and_then(Value::as_i64) {
        Some(n) if n >= 1 => n,
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_workflow_trial",
                "expectedRevision required",
            );
        }
    };
    let bid = bot_id.to_string();
    let tid = trial_id.to_string();
    let workflow_name = body.get("name").and_then(Value::as_str).map(str::to_string);
    let workflow_description = body
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    let target_workflow_id = body
        .get("workflowId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let awaiting_revision = body
        .get("awaitingRevision")
        .or_else(|| body.get("expectedVersion"))
        .and_then(Value::as_i64);
    let expected_sha256 = body
        .get("expectedSha256")
        .and_then(Value::as_str)
        .map(str::to_string);

    let res = run_db(ctx.db, move |db| {
        let (canonical_bot_id, epoch) = db.get_workflow_trial_policy_epoch(&bid)?;
        let meta = db.get_workflow_trial_meta(&canonical_bot_id, &tid)?;
        let (autonomy, project_id) = bot_autonomy_and_project(db, &canonical_bot_id)?;
        let effective_project = project_id.or(meta.project_id);
        let (_, live_tools_sha) = build_tool_catalog(
            &canonical_bot_id,
            effective_project.as_deref(),
            &meta.trigger_profile,
            epoch,
            autonomy,
        );
        let adopt_input = AdoptTrialInput {
            bot_id: canonical_bot_id,
            trial_id: tid,
            expected_revision,
            workflow_name,
            workflow_description,
            target_workflow_id,
            awaiting_revision,
            expected_sha256,
            live_tools_sha256: live_tools_sha,
        };
        db.adopt_workflow_trial(&adopt_input)
    })
    .await;
    match res {
        Ok(payload) => reply_json(ctx, StatusCode::CREATED, true, payload).await,
        Err(e) => db_error_response(e, &ctx.as_batch1()),
    }
}
