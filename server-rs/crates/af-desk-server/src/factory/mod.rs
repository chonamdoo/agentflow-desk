pub mod af_port;
pub mod deployment_port;
pub mod follow_ups;
pub mod github_gh;
pub mod health_port;
pub mod loop_task;
pub mod ports;
pub mod revert_port;
mod signed_readiness;
pub mod vision;

use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::DbError;
use af_desk_db::factory::{
    FactoryPassOutcome, FactoryRevertScan, FactoryTuningPatch, SpotCheckFilingReservation,
    normalize_factory_autonomy_mode,
};
use af_desk_db::post_merge_watch::LimitsWriter;
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::write::{GlobalFactoryCommand, new_uuid, now_iso};
use af_factory_core::{
    BoardRunCheck, FactoryLimits, IssueRef, ItemEvent, ItemStage, LimitValidationError, LoopPhase,
    MAX_FACTORY_FIX_ATTEMPTS, PostMergeWatch, Rejected, RevertCommit, SpecDecision, Timestamp,
    WorkType, admit_issue, classify_by_labels, merge_protected_paths_into_limits,
    next as next_factory_item_state, parse_reverted_shas_from_commit_message,
    parse_vision_protected_paths, validate_limits_for_mode,
};
use af_protocol::factory::{
    AUTO_MERGE_UNAVAILABLE_MESSAGE, FactorySpotCheckRequest, KNOWN_FACTORY_LIMIT_KEYS,
    KNOWN_FACTORY_TUNING_KEYS,
};
use bytes::Bytes;
use chrono::DateTime;
use http::header::{CACHE_CONTROL, ETAG, HeaderValue, IF_MATCH};
use http::{HeaderMap, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use url::Url;

use crate::agy_routing::validate_readonly_web_url;
use crate::boot_hold::{boot_hold_response, is_boot_hold_blocked_autonomy_mode};
use crate::capability::State;
use crate::config::HostMode;
use crate::factory::loop_task::FactorySupervisor;
use crate::factory::ports::RepoRef;
use crate::factory::vision::{
    VisionCommitError, VisionPolicyError, VisionWriteError, parse_expected_rev_token,
    parse_if_match_rev, read_project_vision, resolve_project_effective_limits,
    write_project_vision_conditional_with_commit,
};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::RouteRequest;
use crate::http_primitives::{parse_query_map, run_db};
use crate::publish_credential::strip_publish_credential_env;
use crate::routes_wave0::json_response_opts;

pub trait FactoryHost: Send + Sync {
    fn factory_supervisor(&self) -> Option<std::sync::Arc<FactorySupervisor>>;
    fn card_commit_lock(
        &self,
        room_id: &str,
        card_id: &str,
    ) -> std::sync::Arc<tokio::sync::Mutex<()>>;
    fn session_state(&self) -> &std::sync::Arc<crate::session_state::SessionRuntimeState>;
}

pub struct FactoryRouteContext<'a> {
    pub request: RouteRequest<'a>,
    pub state: &'a dyn FactoryHost,
}

impl<'a> std::ops::Deref for FactoryRouteContext<'a> {
    type Target = RouteRequest<'a>;

    fn deref(&self) -> &Self::Target {
        &self.request
    }
}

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
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let (status, code) = err.http_status_and_code();
    ctx.err(status, code, &err.to_string())
}

fn vision_policy_error_response(
    err: VisionPolicyError,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let (status, code) = err.http_status_and_code();
    ctx.err(status, code, &err.to_string())
}

pub fn limits_writer(actor: &str, supervisor: Option<&FactorySupervisor>) -> LimitsWriter {
    let watch_unavailable = match supervisor {
        Some(supervisor) => supervisor.post_merge_watch_unavailable(),
        None => match loop_task::post_merge_watch::capability_state() {
            State::Available => None,
            State::Unavailable(reason) => Some(reason),
        },
    };
    LimitsWriter {
        is_owner: crate::http_primitives::is_owner_approval_actor(actor),
        watch_unavailable,
    }
}

pub(crate) fn health_address(raw: &str) -> Result<Url, String> {
    let url = validate_readonly_web_url(raw)?;
    if url.scheme() == "https" {
        Ok(url)
    } else {
        Err("Only https URLs are allowed".to_string())
    }
}

pub fn refused_health_address(limits: Option<&Value>) -> Option<String> {
    let address = limits?.pointer("/postMergeWatch/healthUrl")?.as_str()?;
    health_address(address)
        .err()
        .map(|reason| format!("Invalid limits.postMergeWatch.healthUrl: {reason}"))
}

enum FactoryLimitsInputError {
    InvalidRequest(String),
    AutoMergeUnavailable,
}

impl FactoryLimitsInputError {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::AutoMergeUnavailable => "auto_merge_unavailable",
        }
    }
}

impl std::fmt::Display for FactoryLimitsInputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRequest(message) => f.write_str(message),
            Self::AutoMergeUnavailable => f.write_str(AUTO_MERGE_UNAVAILABLE_MESSAGE),
        }
    }
}

fn validate_factory_limits_json(
    raw: &Value,
) -> Result<Option<FactoryLimits>, FactoryLimitsInputError> {
    if raw.is_null() {
        return Ok(None);
    }
    let Some(map) = raw.as_object() else {
        return Err(FactoryLimitsInputError::InvalidRequest(
            "limits must be an object or null".to_string(),
        ));
    };
    for key in map.keys() {
        if !KNOWN_FACTORY_LIMIT_KEYS.contains(&key.as_str()) {
            return Err(FactoryLimitsInputError::InvalidRequest(format!(
                "Unknown factory limit key: {key}"
            )));
        }
    }
    let parsed = serde_json::from_value::<FactoryLimits>(raw.clone()).map_err(|err| {
        FactoryLimitsInputError::InvalidRequest(format!("Invalid factory limits: {err}"))
    })?;
    if parsed.auto_merge {
        return Err(FactoryLimitsInputError::AutoMergeUnavailable);
    }
    if parsed.max_fix_attempts > MAX_FACTORY_FIX_ATTEMPTS {
        return Err(FactoryLimitsInputError::InvalidRequest(format!(
            "maxFixAttempts must be between 0 and {MAX_FACTORY_FIX_ATTEMPTS}"
        )));
    }
    Ok(Some(parsed))
}

pub fn validate_factory_settings_write(
    limits: Option<&Value>,
    tuning: Option<&Value>,
) -> Result<FactoryTuningPatch, (StatusCode, &'static str, String)> {
    if let Some(lim) = limits {
        if let Err(err) = validate_factory_limits_json(lim) {
            let status = match err {
                FactoryLimitsInputError::InvalidRequest(_) => StatusCode::BAD_REQUEST,
                FactoryLimitsInputError::AutoMergeUnavailable => StatusCode::CONFLICT,
            };
            return Err((status, err.code(), err.to_string()));
        }
        if let Some(reason) = refused_health_address(Some(lim)) {
            return Err((StatusCode::BAD_REQUEST, "invalid_request", reason));
        }
    }
    let Some(tuning_val) = tuning else {
        return Ok(FactoryTuningPatch::default());
    };
    if tuning_val.is_null() {
        return Ok(FactoryTuningPatch {
            spot_check_percent: Some(None),
            learn_from_reviews: Some(None),
        });
    }
    let Some(tuning_obj) = tuning_val.as_object() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "tuning must be an object or null".to_string(),
        ));
    };
    for key in tuning_obj.keys() {
        if !KNOWN_FACTORY_TUNING_KEYS.contains(&key.as_str()) {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("Unknown factory tuning key: {key}"),
            ));
        }
    }
    let spot_check_percent = match tuning_obj.get("spotCheckPercent") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(value) => match value.as_u64().filter(|n| *n <= 100) {
            Some(n) => Some(Some(n as u8)),
            None => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "tuning.spotCheckPercent must be an integer from 0 to 100 or null".to_string(),
                ));
            }
        },
    };
    let learn_from_reviews = match tuning_obj.get("learnFromReviews") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Bool(enabled)) => Some(Some(*enabled)),
        Some(_) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "tuning.learnFromReviews must be a boolean or null".to_string(),
            ));
        }
    };
    Ok(FactoryTuningPatch {
        spot_check_percent,
        learn_from_reviews,
    })
}

fn resolve_effective_limits(
    requested: Option<&Value>,
    stored: Option<&Value>,
) -> Result<FactoryLimits, serde_json::Error> {
    match requested {
        Some(Value::Null) => Ok(FactoryLimits::default()),
        Some(lim) => serde_json::from_value(lim.clone()),
        None => Ok(loop_task::parse_factory_limits(stored)),
    }
}

fn limit_validation_error_response(
    err: LimitValidationError,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let (status, message) = match err {
        LimitValidationError::DailyBudgetRequired => (
            StatusCode::CONFLICT,
            "A positive dailyBudgetUsd limit is required before enabling software_factory or dark_factory mode",
        ),
        LimitValidationError::AutoMergeUnavailable => {
            (StatusCode::CONFLICT, AUTO_MERGE_UNAVAILABLE_MESSAGE)
        }
        LimitValidationError::InvalidItemBudget => (
            StatusCode::BAD_REQUEST,
            "itemBudgetUsd must be a positive finite number",
        ),
        LimitValidationError::InvalidMaxFixAttempts => (
            StatusCode::BAD_REQUEST,
            "maxFixAttempts must be between 0 and 2",
        ),
    };
    ctx.err(status, err.code(), message)
}

fn public_id(aliases: &Registry, value: &mut Value, pointer: &str) {
    if let Some(Value::String(id)) = value.pointer_mut(pointer) {
        aliases.public_id(id);
    }
}

fn ensure_project_not_archived(
    project: &af_desk_db::models::ProjectRecord,
    ctx: &FactoryRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    project.archived_at.as_ref().map(|_| {
        ctx.err(
            StatusCode::CONFLICT,
            "project_archived",
            "The project is archived",
        )
    })
}

fn project_max_fix_attempts(db: &af_desk_db::DeskDb, project_id: &str) -> u32 {
    db.get_project(project_id)
        .ok()
        .map(|p| loop_task::parse_factory_limits(p.factory_limits.as_ref()))
        .map(|l| l.effective_max_fix_attempts())
        .unwrap_or(MAX_FACTORY_FIX_ATTEMPTS)
}

fn ensure_active_project_db(db: &af_desk_db::DeskDb, project_id: &str) -> Result<(), DbError> {
    let project = db.get_project(project_id)?;
    if project.archived_at.is_some() {
        return Err(DbError::Conflict {
            code: "project_archived",
            message: "The project is archived".to_string(),
        });
    }
    Ok(())
}

fn project_response(
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
    status: StatusCode,
    mut value: Value,
) -> Response<Full<Bytes>> {
    if value.get("projectId").is_some() {
        public_id(aliases, &mut value, "/projectId");
        public_id(aliases, &mut value, "/project/id");
    } else {
        public_id(aliases, &mut value, "/item/projectId");
    }
    json_response_opts(status, &value, ctx.csp_host, ctx.skip_csp)
}

/// Handles Dark Factory global and project-scoped API routes.
pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &FactoryRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    handle_with_headers(method, path, None, ctx).await
}

pub async fn handle_with_headers(
    method: &Method,
    path: &str,
    headers: Option<&HeaderMap>,
    ctx: &FactoryRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    let q = parse_query_map(ctx.raw_query);

    if path == "/factory/kill-switch" && *method == Method::GET {
        let dir = ctx.data_dir.to_path_buf();
        return Some(
            match run_db(ctx.db, move |db| db.global_factory_state(&dir)).await {
                Ok(state) => json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp),
                Err(err) => ctx.db_error(err),
            },
        );
    }
    if path == "/factory/kill-switch" && *method == Method::POST {
        return Some(handle_global_kill_switch_post(ctx).await);
    }

    let rest = path.strip_prefix("/projects/")?;
    let (pid, tail) = rest.split_once('/')?;
    if !matches!(tail, "factory" | "autonomy" | "kill-switch" | "vision")
        && !tail.starts_with("factory/")
    {
        return None;
    }
    let aliases = match run_db(ctx.db, Registry::aliases).await {
        Ok(aliases) => aliases,
        Err(err) => return Some(ctx.db_error(err)),
    };
    let aliases = &aliases;
    let mut project_id = pid.to_string();
    aliases.storage_id(&mut project_id);

    match (method, tail) {
        (&Method::GET, "factory") => {
            let pid_read = project_id.clone();
            let res = run_db(ctx.db, move |db| db.get_factory_project_state(&pid_read)).await;
            Some(match res {
                Ok(mut v) => {
                    public_id(aliases, &mut v, "/loop/projectId");
                    if let Some(digests) = v.get_mut("digests").and_then(Value::as_array_mut) {
                        for digest in digests {
                            public_id(aliases, digest, "/digest/projectId");
                        }
                    }
                    let loop_field = |field: &str| {
                        v.pointer(&format!("/loop/loop/{field}"))
                            .cloned()
                            .unwrap_or(Value::Null)
                    };
                    let start_throttle = loop_field("startThrottle");
                    let worker_refusal = loop_field("workerRefusal");
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("startThrottle".to_string(), start_throttle);
                        obj.insert("workerRefusal".to_string(), worker_refusal);
                        match ctx.state.factory_supervisor() {
                            Some(sup) => {
                                if let Some(live) = sup.live_worker_status_for_project(&project_id)
                                {
                                    obj.insert("worker".to_string(), live.to_json());
                                }
                            }
                            None => {
                                obj.insert(
                                    "worker".to_string(),
                                    loop_task::FactoryWorkerStatus::detached().to_json(),
                                );
                            }
                        }
                    }
                    project_response(aliases, ctx, StatusCode::OK, v)
                }
                Err(err) => ctx.db_error(err),
            })
        }
        (&Method::PUT, "autonomy") => {
            Some(handle_project_autonomy_put(project_id, aliases, ctx).await)
        }
        (&Method::POST, "kill-switch") => {
            Some(handle_project_kill_switch_post(project_id, aliases, ctx).await)
        }
        (&Method::POST, "factory/resume") => {
            Some(handle_project_resume(project_id, aliases, ctx).await)
        }
        (&Method::POST, "factory/tick") => {
            Some(handle_project_tick_or_scout(project_id, "tick", aliases, ctx).await)
        }
        (&Method::POST, "factory/scout") => {
            Some(handle_project_tick_or_scout(project_id, "scout", aliases, ctx).await)
        }
        (&Method::GET, "vision") => Some(handle_vision_get(project_id, aliases, ctx).await),
        (&Method::PUT, "vision") => {
            Some(handle_vision_put(project_id, aliases, headers, ctx).await)
        }
        (&Method::POST, "factory/admit") => {
            Some(handle_project_admit(project_id, aliases, ctx).await)
        }
        (&Method::POST, "factory/set-type") => {
            Some(follow_ups::handle_set_type(project_id, aliases, ctx).await)
        }
        (&Method::GET, "factory/scorecard") => {
            let days = q
                .get("days")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(30);
            Some(handle_project_scorecard_get(project_id, days, aliases, ctx).await)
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
                Ok(mut v) => {
                    public_id(aliases, &mut v, "/digest/projectId");
                    project_response(aliases, ctx, StatusCode::CREATED, v)
                }
                Err(err) => ctx.db_error(err),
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
                    Err(err) => ctx.db_error(err),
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
                        Ok(v) => project_response(aliases, ctx, StatusCode::OK, v),
                        Err(err) => ctx.db_error(err),
                    });
                }
                if *method == Method::POST {
                    return handle_factory_item_action(project_id, item_id, action?, aliases, ctx)
                        .await;
                }
            }
            None
        }
    }
}

async fn handle_global_kill_switch_post(ctx: &FactoryRouteContext<'_>) -> Response<Full<Bytes>> {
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
    if active && let Some(sup) = ctx.state.factory_supervisor() {
        sup.set_global_kill_switch(true);
    }
    let dir = ctx.data_dir.to_path_buf();
    let result = run_db(ctx.db, move |db| {
        db.apply_global_factory_command(&dir, command)
    })
    .await;
    match result {
        Ok(state) => {
            if !active && let Some(sup) = ctx.state.factory_supervisor() {
                sup.set_global_kill_switch(false);
            }
            json_response_opts(StatusCode::OK, &state, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => ctx.db_error(err),
    }
}

async fn handle_project_autonomy_put(
    project_id: String,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(body_obj) = body.as_object() else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "request body must be an object",
        );
    };
    for key in body_obj.keys() {
        if !matches!(
            key.as_str(),
            "mode" | "autonomyMode" | "limits" | "factoryLimits" | "tuning"
        ) {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("Unknown autonomy setting key: {key}"),
            );
        }
    }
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
    if ctx.host_state.current_mode() == HostMode::BootHold
        && is_boot_hold_blocked_autonomy_mode(mode)
    {
        return boot_hold_response(ctx.csp_host, ctx.skip_csp);
    }
    let limits = body
        .get("limits")
        .or_else(|| body.get("factoryLimits"))
        .cloned();
    let extra_limits = body
        .get("factoryLimits")
        .filter(|_| body.get("limits").is_some());
    if let Some(extra_limits) = extra_limits
        && let Err((status, code, msg)) = validate_factory_settings_write(Some(extra_limits), None)
    {
        return ctx.err(status, code, &msg);
    }
    let tuning_patch = match validate_factory_settings_write(limits.as_ref(), body.get("tuning")) {
        Ok(patch) => patch,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };
    let requires_autonomous_gate = matches!(mode, "software_factory" | "dark_factory");
    if requires_autonomous_gate {
        let flags = match read_global_factory_flags(ctx.data_dir) {
            Ok(flags) => flags,
            Err(err) => return ctx.db_error(err),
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
        Err(err) => return ctx.db_error(err),
    };
    if let Some(resp) = ensure_project_not_archived(&project, ctx) {
        return resp;
    }

    if let Some(watch) = extra_limits.and_then(|v| v.get("postMergeWatch"))
        && project
            .factory_limits
            .as_ref()
            .and_then(|v| v.get("postMergeWatch"))
            != Some(watch)
    {
        if !watch.is_object() {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "limits.postMergeWatch must be an object",
            );
        }
        if let Err(err) = serde_json::from_value::<PostMergeWatch>(watch.clone()) {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                &format!("Invalid limits.postMergeWatch: {err}"),
            );
        }
    }

    let vision_protected_paths = if requires_autonomous_gate {
        match resolve_project_effective_limits(
            Path::new(&project.path),
            &project.vision_path,
            &FactoryLimits::default(),
        ) {
            Ok(resolved) if resolved.vision_exists && resolved.vision_non_empty => {
                resolved.vision_protected_paths
            }
            Ok(_) => {
                return ctx.err(
                    StatusCode::CONFLICT,
                    "vision_required",
                    "A non-empty VISION.md document is required before enabling software_factory or dark_factory mode",
                );
            }
            Err(err) => return vision_policy_error_response(err, ctx),
        }
    } else {
        Vec::new()
    };

    let base_limits =
        match resolve_effective_limits(limits.as_ref(), project.factory_limits.as_ref()) {
            Ok(parsed) => parsed,
            Err(err) => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    &format!("Invalid factory limits: {err}"),
                );
            }
        };
    let effective_limits = merge_protected_paths_into_limits(&base_limits, &vision_protected_paths);
    let core_mode = loop_task::parse_autonomy_mode(mode);
    if requires_autonomous_gate
        && let Err(err) = validate_limits_for_mode(core_mode, &effective_limits)
    {
        return limit_validation_error_response(err, ctx);
    }

    let limits_writer = limits_writer(ctx.actor, ctx.state.factory_supervisor().as_deref());
    let pid_notify = project_id.clone();
    let enabled_at_ts = ctx
        .state
        .factory_supervisor()
        .map(|sup| sup.clock_now())
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    let held_notices = match ctx.state.factory_supervisor() {
        Some(sup) if !requires_autonomous_gate => Some(sup.hold_worker_notices(&project_id).await),
        _ => None,
    };
    let res = run_db(ctx.db, move |db| {
        db.set_project_factory_mode_with_tuning_at(
            &project_id,
            mode,
            limits.as_ref(),
            tuning_patch,
            enabled_at_ts,
            limits_writer,
        )
    })
    .await;
    match res {
        Ok(v) => {
            if let Some(sup) = ctx.state.factory_supervisor() {
                match held_notices {
                    Some(held) => {
                        if let Err(err) = sup.retire_manual_project(&pid_notify, held).await {
                            eprintln!("factory worker notices stay open for {pid_notify}: {err}");
                        }
                    }
                    None => sup.notify_project(&pid_notify),
                }
            }
            project_response(aliases, ctx, StatusCode::OK, v)
        }
        Err(err) => ctx.db_error(err),
    }
}

async fn handle_project_kill_switch_post(
    project_id: String,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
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
    let pid_notify = project_id.clone();
    if body["mode"] == "drain" {
        let flags = match read_global_factory_flags(ctx.data_dir) {
            Ok(flags) => flags,
            Err(err) => return ctx.db_error(err),
        };
        if flags.kill_switch {
            return ctx.err(
                StatusCode::CONFLICT,
                "drain_unavailable",
                "Global factory kill switch is already active",
            );
        }
        let drain_limit_min = body.get("drainLimitMin").map(Value::as_u64);
        let now_ts = ctx
            .state
            .factory_supervisor()
            .map(|sup| sup.clock_now())
            .unwrap_or_else(|| chrono::Utc::now().timestamp());
        let res = run_db(ctx.db, move |db| {
            db.start_project_drain(&project_id, drain_limit_min, now_ts)
        })
        .await;
        return match res {
            Ok(v) => {
                let is_draining = v["draining"].as_bool() == Some(true);
                let is_stopped = v["killSwitch"].as_bool() == Some(true);
                if let Some(sup) = ctx.state.factory_supervisor() {
                    if is_draining {
                        let deadline_ts = v
                            .pointer("/drain/deadline")
                            .and_then(Value::as_str)
                            .and_then(|s| DateTime::parse_from_rfc3339(s.trim()).ok())
                            .map(|dt| dt.timestamp());
                        sup.set_project_draining(&pid_notify, true);
                        sup.set_project_drain_deadline(&pid_notify, deadline_ts);
                        sup.notify_project_if_tracked(&pid_notify);
                    } else if is_stopped {
                        sup.set_project_draining(&pid_notify, false);
                        sup.set_project_drain_deadline(&pid_notify, None);
                        sup.set_project_kill_switch(&pid_notify, true);
                    }
                }
                if is_stopped {
                    crate::completion_checks::abort_running_checks_if_stopped(
                        ctx.db,
                        ctx.state.session_state(),
                    )
                    .await;
                }
                project_response(aliases, ctx, StatusCode::OK, v)
            }
            Err(err) => ctx.db_error(err),
        };
    }
    let res = run_db(ctx.db, move |db| {
        db.set_project_kill_switch(&project_id, true)
    })
    .await;
    match res {
        Ok(v) => {
            if let Some(sup) = ctx.state.factory_supervisor() {
                sup.set_project_draining(&pid_notify, false);
                sup.set_project_drain_deadline(&pid_notify, None);
                sup.set_project_kill_switch(&pid_notify, true);
            }
            crate::completion_checks::abort_running_checks_if_stopped(
                ctx.db,
                ctx.state.session_state(),
            )
            .await;
            project_response(aliases, ctx, StatusCode::OK, v)
        }
        Err(err) => ctx.db_error(err),
    }
}

async fn handle_project_resume(
    project_id: String,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    let stop_check = run_db(ctx.db, move |db| {
        Ok(crate::policy_shadow::enforce_stop_policy(
            db, host_mode, false, false,
        ))
    })
    .await;
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
        return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
    }
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return ctx.db_error(err),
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
    let pid_notify = project_id.clone();
    let res = run_db(ctx.db, move |db| db.resume_project_factory(&project_id)).await;
    match res {
        Ok(v) => {
            if let Some(sup) = ctx.state.factory_supervisor() {
                sup.mark_project_resumed(&pid_notify);
                sup.set_project_draining(&pid_notify, false);
                sup.set_project_drain_deadline(&pid_notify, None);
                sup.set_project_kill_switch(&pid_notify, false);
                let is_autonomous = v["project"]["autonomyMode"]
                    .as_str()
                    .is_some_and(|m| matches!(m, "software_factory" | "dark_factory"));
                if is_autonomous {
                    sup.notify_project(&pid_notify);
                }
            }
            project_response(aliases, ctx, StatusCode::OK, v)
        }
        Err(err) => ctx.db_error(err),
    }
}

async fn handle_project_tick_or_scout(
    project_id: String,
    action: &'static str,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    let stop_check = run_db(ctx.db, move |db| {
        Ok(crate::policy_shadow::enforce_stop_policy(
            db, host_mode, false, false,
        ))
    })
    .await;
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
        return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
    }
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return ctx.db_error(err),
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
    let pid_validate = project_id.clone();
    let project = match run_db(ctx.db, move |db| {
        db.validate_factory_control_target(&pid_validate, action)
    })
    .await
    {
        Ok(proj) => proj,
        Err(err) => return ctx.db_error(err),
    };
    if let Some(sup) = ctx.state.factory_supervisor() {
        let report = match sup
            .run_pass(&project_id, loop_task::PassTrigger::Tick)
            .await
        {
            Ok(report) => report,
            Err(err) => {
                let (status, code) = if err == "project_not_found" {
                    (StatusCode::NOT_FOUND, "project_not_found")
                } else if err == "project_archived" {
                    (StatusCode::CONFLICT, "project_archived")
                } else {
                    (StatusCode::INTERNAL_SERVER_ERROR, "factory_pass_failed")
                };
                return ctx.err(status, code, &err);
            }
        };
        let executed_count = report
            .intaken_queued
            .saturating_add(report.intaken_ignored)
            .saturating_add(report.builds_started)
            .saturating_add(report.spec_requests)
            .saturating_add(report.runs_adopted)
            .saturating_add(report.runs_completed)
            .saturating_add(report.published_prs)
            .saturating_add(report.aborted_runs)
            .saturating_add(report.gates_evaluated)
            .saturating_add(report.ready_items)
            .saturating_add(report.head_moves)
            .saturating_add(report.cleanup_events)
            .saturating_add(report.inbox_raised)
            .saturating_add(report.inbox_resolved);
        let executed = executed_count > 0;
        let has_repo = loop_task::resolve_project_repo(&project).is_some();
        let fallback_reason = if !executed && action == "scout" && !has_repo {
            "github_repo_not_configured".to_string()
        } else {
            String::new()
        };
        let phase_wire = match report.phase {
            LoopPhase::Stopped => "stopped",
            LoopPhase::Paused => "paused",
            LoopPhase::Verifying => "verifying",
            LoopPhase::Building => "building",
            LoopPhase::Idle => "idle",
        };
        let outcome = FactoryPassOutcome {
            action: action.to_string(),
            state: phase_wire.to_string(),
            executed,
            executed_count,
            intaken_queued: report.intaken_queued,
            intaken_ignored: report.intaken_ignored,
            builds_started: report.builds_started,
            fallback_reason,
            worker: report.worker.to_json(),
        };
        let res = run_db(ctx.db, move |db| {
            db.record_factory_pass_outcome(&project_id, &outcome)
        })
        .await;
        return match res {
            Ok(v) => project_response(aliases, ctx, StatusCode::OK, v),
            Err(err) => ctx.db_error(err),
        };
    }
    let res = run_db(ctx.db, move |db| {
        db.record_factory_idle_probe(&project_id, action)
    })
    .await;
    match res {
        Ok(v) => project_response(aliases, ctx, StatusCode::OK, v),
        Err(err) => ctx.db_error(err),
    }
}

async fn handle_project_admit(
    project_id: String,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    let stop_check = run_db(ctx.db, move |db| {
        Ok(crate::policy_shadow::enforce_stop_policy(
            db, host_mode, false, false,
        ))
    })
    .await;
    if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
        return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
    }
    let flags = match read_global_factory_flags(ctx.data_dir) {
        Ok(flags) => flags,
        Err(err) => return ctx.db_error(err),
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
    if !body.is_object() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object body",
        );
    }
    let pid_check = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_check)).await {
        Ok(proj) => proj,
        Err(err) => return ctx.db_error(err),
    };
    if let Some(resp) = ensure_project_not_archived(&project, ctx) {
        return resp;
    }
    if project.kill_switch {
        return ctx.err(
            StatusCode::CONFLICT,
            "project_kill_switch_active",
            "Project kill-switch is active; resume the project factory first",
        );
    }
    if let Err((code, message)) = validate_admit_stage(&body) {
        return ctx.err(StatusCode::BAD_REQUEST, code, message);
    }
    let explicit_work_type = match parse_optional_admit_work_type(&body) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    let explicit_title = match parse_optional_admit_title(&body) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    let lookup_item_id = match parse_optional_non_empty_str_field(
        &body,
        &["itemId", "id"],
        "invalid_request",
        "Field 'itemId' must be a non-empty string",
    ) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    let lookup_work_key = match parse_optional_non_empty_str_field(
        &body,
        &["workKey"],
        "invalid_work_key",
        "Field 'workKey' must be a non-empty string",
    ) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    let labels = match parse_optional_labels(&body) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    let explicit_created_at = match parse_optional_created_at(&body) {
        Ok(v) => v,
        Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
    };
    if lookup_item_id.is_none() && lookup_work_key.is_none() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_work_key",
            "Expected non-empty workKey or itemId",
        );
    }
    let item_id = lookup_item_id.clone().unwrap_or_else(new_uuid);
    let project_repo = loop_task::resolve_project_repo(&project);
    let parsed_key = match lookup_work_key.as_deref() {
        Some(raw) => match parse_admit_work_key(raw, project_repo.as_ref(), &item_id) {
            Ok(parsed) => Some(parsed),
            Err((code, message)) => return ctx.err(StatusCode::BAD_REQUEST, code, message),
        },
        None => None,
    };
    let is_autonomous = matches!(
        project.autonomy_mode.as_str(),
        "software_factory" | "dark_factory"
    );
    enum AdmitLookup {
        ById(af_desk_db::factory::FactoryItemStateRow),
        ByWorkKey(af_desk_db::factory::FactoryItemStateRow),
        OriginCollision { work_key: String, number: u64 },
        None,
    }
    let pid_state_lookup = project_id.clone();
    let id_for_lookup = lookup_item_id.clone();
    let canonical_for_lookup = parsed_key
        .as_ref()
        .filter(|pk| pk.canonical_work_key != "work")
        .map(|pk| pk.canonical_work_key.clone());
    let raw_for_lookup = parsed_key
        .as_ref()
        .filter(|pk| pk.canonical_work_key != "work" && pk.raw_work_key != pk.canonical_work_key)
        .map(|pk| pk.raw_work_key.clone());
    let issue_number_for_lookup = parsed_key
        .as_ref()
        .filter(|pk| pk.is_issue)
        .map(|pk| pk.number);
    let existing_state = match run_db(ctx.db, move |db| {
        if let Some(ref iid) = id_for_lookup
            && let Some(row) = db.get_factory_item_state(&pid_state_lookup, iid)?
        {
            return Ok(AdmitLookup::ById(row));
        }
        if let Some(ref wk) = canonical_for_lookup
            && let Some(row) = db.find_factory_item_state_by_work_key(&pid_state_lookup, wk)?
        {
            return Ok(AdmitLookup::ByWorkKey(row));
        }
        if let Some(ref raw_wk) = raw_for_lookup
            && let Some(row) = db.find_factory_item_state_by_work_key(&pid_state_lookup, raw_wk)?
        {
            return Ok(AdmitLookup::ByWorkKey(row));
        }
        if let Some(issue_number) = issue_number_for_lookup {
            let states = db.list_factory_item_states(&pid_state_lookup)?;
            if let Some(wk) = canonical_for_lookup.as_deref()
                && let Some(row) = states
                    .iter()
                    .find(|r| r.work_key.eq_ignore_ascii_case(wk))
                    .cloned()
            {
                return Ok(AdmitLookup::ByWorkKey(row));
            }
            if let Some(colliding) = states.iter().find(|r| r.state.issue.number == issue_number) {
                return Ok(AdmitLookup::OriginCollision {
                    work_key: colliding.work_key.clone(),
                    number: issue_number,
                });
            }
        }
        Ok(AdmitLookup::None)
    })
    .await
    {
        Ok(row) => row,
        Err(err) => return ctx.db_error(err),
    };
    let actor = if ctx.actor.trim().is_empty() {
        "human".to_string()
    } else {
        ctx.actor.trim().to_string()
    };
    let existing_row = match existing_state {
        AdmitLookup::OriginCollision { work_key, number } => {
            return ctx.err(
                StatusCode::CONFLICT,
                "factory_item_origin_exists",
                &format!(
                    "A factory item with origin issue:{number} ({work_key}) already exists in this project"
                ),
            );
        }
        AdmitLookup::ByWorkKey(row)
            if lookup_item_id.is_some() || row.state.stage() != ItemStage::Ignored =>
        {
            return ctx.err(
                StatusCode::CONFLICT,
                "factory_item_work_key_exists",
                &format!(
                    "A factory item for {} already exists in this project",
                    row.work_key
                ),
            );
        }
        AdmitLookup::ById(row) | AdmitLookup::ByWorkKey(row) => Some(row),
        AdmitLookup::None => None,
    };
    if let Some(row) = existing_row {
        let work_type = explicit_work_type
            .or(row.state.work_type)
            .unwrap_or(WorkType::Chore);
        let event = ItemEvent::Admitted {
            by: actor,
            work_type,
            request_id: new_uuid(),
        };
        let pid_apply = project_id.clone();
        let pid_notify = project_id.clone();
        let at = now_iso();
        let res = run_db(ctx.db, move |db| {
            let updated =
                db.apply_item_event_for_active_project(&pid_apply, &row.id, row.rev, &event, &at)?;
            let max_fix = project_max_fix_attempts(db, &pid_apply);
            updated.to_api_json_with_max_fix_attempts(max_fix)
        })
        .await;
        return match res {
            Ok(v) => {
                if let Some(sup) = ctx.state.factory_supervisor() {
                    if is_autonomous {
                        sup.notify_project(&pid_notify);
                    } else {
                        sup.notify_project_if_tracked(&pid_notify);
                    }
                }
                project_response(aliases, ctx, StatusCode::OK, v)
            }
            Err(err) => ctx.db_error(err),
        };
    }

    let Some(parsed_key) = parsed_key else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "item_not_found",
            &format!("Factory item {item_id} not found"),
        );
    };
    let title = explicit_title.unwrap_or_else(|| parsed_key.canonical_work_key.clone());
    let work_type = explicit_work_type
        .or_else(|| classify_by_labels(&labels))
        .unwrap_or_else(|| loop_task::classify_by_keywords(&title));
    let created_at = explicit_created_at.unwrap_or_else(|| {
        ctx.state
            .factory_supervisor()
            .map(|sup| sup.clock_now())
            .unwrap_or_else(|| chrono::Utc::now().timestamp())
    });
    let request_id = new_uuid();
    let issue_ref = IssueRef {
        repo: parsed_key.repo,
        number: parsed_key.number,
        title,
        author: actor.clone(),
        labels,
        created_at,
    };
    let ignored_state = match admit_issue(item_id, issue_ref, false, work_type, None) {
        Ok(state) => state,
        Err(err) => {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", &err.to_string());
        }
    };
    let event = ItemEvent::Admitted {
        by: actor,
        work_type,
        request_id,
    };
    let item_state = match next_factory_item_state(&ignored_state, event.clone()) {
        Ok(state) => state,
        Err(err) => {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", &err.to_string());
        }
    };
    let canonical_work_key = parsed_key.canonical_work_key;
    let pid_notify = project_id.clone();
    let at = now_iso();
    let res = run_db(ctx.db, move |db| {
        let inserted = db.insert_factory_item_state(
            &project_id,
            &canonical_work_key,
            &item_state,
            &event,
            &at,
        )?;
        let max_fix = project_max_fix_attempts(db, &project_id);
        inserted.to_api_json_with_max_fix_attempts(max_fix)
    })
    .await;
    match res {
        Ok(v) => {
            if let Some(sup) = ctx.state.factory_supervisor() {
                if is_autonomous {
                    sup.notify_project(&pid_notify);
                } else {
                    sup.notify_project_if_tracked(&pid_notify);
                }
            }
            project_response(aliases, ctx, StatusCode::CREATED, v)
        }
        Err(err) => ctx.db_error(err),
    }
}

fn attach_vision_headers(resp: &mut Response<Full<Bytes>>, rev: &str) {
    if let Ok(etag) = HeaderValue::from_str(&format!("\"{rev}\"")) {
        resp.headers_mut().insert(ETAG, etag);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

fn extract_expected_vision_rev(
    headers: Option<&HeaderMap>,
    body: &Value,
) -> Result<Option<String>, String> {
    let header_rev = if let Some(map) = headers {
        let mut iter = map.get_all(IF_MATCH).iter();
        match (iter.next(), iter.next()) {
            (None, _) => None,
            (Some(_), Some(_)) => {
                return Err("Multiple If-Match headers are not supported".to_string());
            }
            (Some(val), None) => {
                let raw = val
                    .to_str()
                    .map_err(|_| "If-Match header must be valid ASCII".to_string())?;
                Some(parse_if_match_rev(raw)?)
            }
        }
    } else {
        None
    };

    let body_rev = match body.get("expectedRev") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(parse_expected_rev_token(s)?),
        Some(_) => {
            return Err("Field 'expectedRev' must be a revision string".to_string());
        }
    };

    match (header_rev, body_rev) {
        (Some(from_header), Some(from_body)) if from_header != from_body => {
            Err("If-Match header does not match expectedRev field".to_string())
        }
        (Some(from_header), _) => Ok(Some(from_header)),
        (None, Some(from_body)) => Ok(Some(from_body)),
        (None, None) => Ok(None),
    }
}

async fn handle_vision_get(
    mut project_id: String,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let pid_lookup = project_id.clone();
    aliases.public_id(&mut project_id);
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return ctx.db_error(err),
    };
    let project_path = PathBuf::from(&project.path);
    let configured_vision_path = project.vision_path.clone();
    let read_result = tokio::task::spawn_blocking(move || {
        read_project_vision(&project_path, &configured_vision_path)
    })
    .await;
    match read_result {
        Ok(Ok(doc)) => {
            let mut resp = json_response_opts(
                StatusCode::OK,
                &json!({
                    "projectId": project_id,
                    "path": doc.path,
                    "exists": doc.exists,
                    "vision": doc.vision,
                    "rev": doc.rev
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
            attach_vision_headers(&mut resp, &doc.rev);
            resp
        }
        Ok(Err(err)) => vision_error_response(err, ctx),
        Err(err) => ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "io_error",
            &format!("Failed to read vision document: {err}"),
        ),
    }
}

async fn handle_vision_put(
    mut project_id: String,
    aliases: &Registry,
    headers: Option<&HeaderMap>,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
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
    let expected_rev = match extract_expected_vision_rev(headers, &body) {
        Ok(rev) => rev,
        Err(msg) => {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_expected_rev", &msg);
        }
    };
    let override_path = match body.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.to_string()),
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "Field 'path' must be a relative path string",
            );
        }
    };
    if let Err(err) = parse_vision_protected_paths(content) {
        return vision_policy_error_response(VisionPolicyError::InvalidProtectedPaths(err), ctx);
    }
    let pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(proj) => proj,
        Err(err) => return ctx.db_error(err),
    };
    if let Some(resp) = ensure_project_not_archived(&project, ctx) {
        return resp;
    }
    if content.trim().is_empty()
        && loop_task::parse_autonomy_mode(&project.autonomy_mode).is_autonomous_factory()
    {
        return vision_policy_error_response(VisionPolicyError::VisionRequired, ctx);
    }
    let project_path = PathBuf::from(&project.path);
    let configured_vision_path = project.vision_path.clone();
    let override_path_for_write = override_path.clone();
    let content_owned = content.to_string();
    let db_for_commit = std::sync::Arc::clone(ctx.db);
    let pid_for_commit = project_id.clone();
    let content_is_empty = content.trim().is_empty();
    let update_vision_path = override_path.is_some();
    let write_result = tokio::task::spawn_blocking(move || {
        write_project_vision_conditional_with_commit(
            &project_path,
            &configured_vision_path,
            override_path_for_write.as_deref(),
            &content_owned,
            expected_rev.as_deref(),
            |doc_path, rename| {
                db_for_commit.with_active_project_vision_write(
                    &pid_for_commit,
                    update_vision_path.then_some(doc_path),
                    |current| {
                        if content_is_empty
                            && loop_task::parse_autonomy_mode(&current.autonomy_mode)
                                .is_autonomous_factory()
                        {
                            return Err(DbError::Conflict {
                                code: "vision_required",
                                message: "A non-empty VISION.md document is required".to_string(),
                            });
                        }
                        Ok(())
                    },
                    || rename().map_err(|err| DbError::Io(std::io::Error::other(err.to_string()))),
                )
            },
        )
    })
    .await;
    let doc = match write_result {
        Ok(Ok(doc)) => doc,
        Ok(Err(VisionCommitError::Write(VisionWriteError::Conflict(current)))) => {
            aliases.public_id(&mut project_id);
            let mut resp = json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": "vision_conflict",
                        "message": "Vision changed since it was loaded; review the latest version before saving."
                    },
                    "projectId": project_id,
                    "path": current.path,
                    "exists": current.exists,
                    "vision": current.vision,
                    "rev": current.rev
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
            attach_vision_headers(&mut resp, &current.rev);
            return resp;
        }
        Ok(Err(VisionCommitError::Write(VisionWriteError::InvalidExpectedRev(msg)))) => {
            return ctx.err(StatusCode::BAD_REQUEST, "invalid_expected_rev", &msg);
        }
        Ok(Err(VisionCommitError::Write(VisionWriteError::Error(err)))) => {
            return vision_error_response(err, ctx);
        }
        Ok(Err(VisionCommitError::Commit(DbError::Conflict {
            code: "vision_required",
            ..
        }))) => {
            return vision_policy_error_response(VisionPolicyError::VisionRequired, ctx);
        }
        Ok(Err(VisionCommitError::Commit(DbError::Io(err)))) => {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "io_error",
                &err.to_string(),
            );
        }
        Ok(Err(VisionCommitError::Commit(err))) => return ctx.db_error(err),
        Ok(Err(VisionCommitError::RollbackFailed {
            commit_error,
            rollback_error,
        })) => {
            eprintln!(
                "vision save commit failed and rollback failed for project {project_id}: commit={commit_error}; rollback={rollback_error}"
            );
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "vision_rollback_failed",
                &format!(
                    "Failed to commit vision update ({commit_error}) and failed to restore previous vision file ({rollback_error})"
                ),
            );
        }
        Err(err) => {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "io_error",
                &format!("Failed to write vision document: {err}"),
            );
        }
    };
    aliases.public_id(&mut project_id);
    let mut resp = json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "projectId": project_id,
            "path": doc.path,
            "exists": doc.exists,
            "vision": doc.vision,
            "rev": doc.rev
        }),
        ctx.csp_host,
        ctx.skip_csp,
    );
    attach_vision_headers(&mut resp, &doc.rev);
    resp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryMode {
    Rereview,
    Rebuild,
}

impl RetryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rereview => "rereview",
            Self::Rebuild => "rebuild",
        }
    }
}

fn parse_optional_retry_mode(
    body: &Value,
) -> Result<Option<RetryMode>, (&'static str, &'static str)> {
    match body.get("mode") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "rereview" => Ok(Some(RetryMode::Rereview)),
            "rebuild" => Ok(Some(RetryMode::Rebuild)),
            _ => Err((
                "invalid_retry_mode",
                "Field 'mode' must be 'rereview' or 'rebuild'",
            )),
        },
        Some(_) => Err((
            "invalid_retry_mode",
            "Field 'mode' must be 'rereview' or 'rebuild'",
        )),
    }
}

fn map_retry_rejected_to_db_error(item_id: &str, rejected: Rejected) -> DbError {
    let code = match &rejected {
        Rejected::TerminalState { .. } => "terminal_factory_item",
        Rejected::NoPrAttached => "no_open_pr",
        Rejected::LiveRunActive { .. } => "live_run_active",
        Rejected::UnconfirmedBuildRun => "unconfirmed_build_run",
        Rejected::ResumeRequired => "resume_required",
        _ => "invalid_factory_transition",
    };
    let message = match &rejected {
        Rejected::NoPrAttached => {
            format!("Item {item_id} has no open pull request to re-review")
        }
        _ => rejected.to_string(),
    };
    DbError::Conflict { code, message }
}

fn spot_check_issue_lock(
    ctx: &FactoryRouteContext<'_>,
    project_id: &str,
    item_id: &str,
) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    ctx.state
        .card_commit_lock(&format!("factory_spot_check:{project_id}"), item_id)
}

enum SpotCheckSubmitOutcome {
    Reserved {
        project_id: String,
        item_id: String,
        repo: RepoRef,
        reservation: SpotCheckFilingReservation,
    },
    RecordedWithoutRepo(Value),
    RecordedWithIssueError(Value, String),
    Recorded(Value),
}

async fn handle_factory_item_action(
    project_id: String,
    item_id: String,
    action: &str,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    match action {
        "retry" => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if !body.is_object() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Expected a JSON object body",
                ));
            }
            let requested_mode = match parse_optional_retry_mode(&body) {
                Ok(mode) => mode,
                Err((code, message)) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, code, message));
                }
            };
            let pid_notify = project_id.clone();
            let res = run_db(ctx.db, move |db| {
                ensure_active_project_db(db, &project_id)?;
                if let Some(row) = db.get_factory_item_state(&project_id, &item_id)? {
                    let resolved_mode = requested_mode.unwrap_or_else(|| {
                        if row.state.attached_pr().is_some() {
                            RetryMode::Rereview
                        } else {
                            RetryMode::Rebuild
                        }
                    });
                    let event = match resolved_mode {
                        RetryMode::Rereview => ItemEvent::Rereview {
                            board_check: BoardRunCheck::Unchecked,
                        },
                        RetryMode::Rebuild => ItemEvent::Retry {
                            new_request_id: new_uuid(),
                            board_check: BoardRunCheck::Unchecked,
                        },
                    };
                    if let Err(rejected) = next_factory_item_state(&row.state, event.clone()) {
                        return Err(map_retry_rejected_to_db_error(&item_id, rejected));
                    }
                    let updated = db.apply_item_event_for_active_project(
                        &project_id,
                        &row.id,
                        row.rev,
                        &event,
                        &now_iso(),
                    )?;
                    let max_fix = project_max_fix_attempts(db, &project_id);
                    return updated.to_api_json_with_max_fix_attempts(max_fix);
                }
                let existing = db.get_factory_item(&project_id, &item_id)?;
                let existing_stage = existing
                    .get("stage")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if matches!(existing_stage.as_str(), "merged" | "rejected" | "reverted") {
                    return Err(DbError::Conflict {
                        code: "terminal_factory_item",
                        message: format!("terminal stage '{existing_stage}' rejects 'retry'"),
                    });
                }
                let has_pr = existing.get("item").is_some_and(|item| {
                    is_open_legacy_pr(item.get("pr")) || is_open_legacy_pr(item.get("ownedPr"))
                });
                let resolved_mode = requested_mode.unwrap_or(if has_pr {
                    RetryMode::Rereview
                } else {
                    RetryMode::Rebuild
                });
                if resolved_mode == RetryMode::Rereview && !has_pr {
                    return Err(DbError::Conflict {
                        code: "no_open_pr",
                        message: format!("Item {item_id} has no open pull request to re-review"),
                    });
                }
                let prev_attempts = existing
                    .get("item")
                    .and_then(|i| i.get("attempts"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let next_stage = if resolved_mode == RetryMode::Rebuild {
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
                        "retryMode": resolved_mode.as_str()
                    }),
                )
            })
            .await;
            Some(match res {
                Ok(v) => {
                    if let Some(sup) = ctx.state.factory_supervisor() {
                        sup.notify_project_if_tracked(&pid_notify);
                    }
                    project_response(aliases, ctx, StatusCode::OK, v)
                }
                Err(err) => ctx.db_error(err),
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
            let pid_notify = project_id.clone();
            let res = run_db(ctx.db, move |db| {
                ensure_active_project_db(db, &project_id)?;
                if let Some(row) = db.get_factory_item_state(&project_id, &item_id)? {
                    let updated = db.apply_item_event_for_active_project(
                        &project_id,
                        &row.id,
                        row.rev,
                        &ItemEvent::Dismiss,
                        &now_iso(),
                    )?;
                    let max_fix = project_max_fix_attempts(db, &project_id);
                    return updated.to_api_json_with_max_fix_attempts(max_fix);
                }
                db.update_factory_item_stage(
                    &project_id,
                    &item_id,
                    "rejected",
                    &json!({ "reason": reason }),
                )
            })
            .await;
            Some(match res {
                Ok(v) => {
                    if let Some(sup) = ctx.state.factory_supervisor() {
                        sup.notify_project_if_tracked(&pid_notify);
                    }
                    project_response(aliases, ctx, StatusCode::OK, v)
                }
                Err(err) => ctx.db_error(err),
            })
        }
        "spec" => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let decision_raw = body
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("approve");
            let spec_decision = match decision_raw {
                "approve" => SpecDecision::Approve,
                "changes_requested" | "request_changes" => SpecDecision::ChangesRequested,
                _ => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "decision must be approve or changes_requested",
                    ));
                }
            };
            let raw_feedback = match body.get("feedback") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => {
                    if s.chars().count() > 4_000 {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "feedback must be at most 4000 characters",
                        ));
                    }
                    Some(s.trim())
                }
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "feedback must be a string",
                    ));
                }
            };
            let feedback = raw_feedback
                .filter(|s| !s.is_empty())
                .map(af_redact::redact_sensitive_text_untruncated);
            if spec_decision == SpecDecision::ChangesRequested && feedback.is_none() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "feedback is required when requesting changes",
                ));
            }
            let expected_version_ms = match body.get("version") {
                None | Some(Value::Null) => None,
                Some(Value::String(raw)) => {
                    let trimmed = raw.trim();
                    match DateTime::parse_from_rfc3339(trimmed) {
                        Ok(dt) if !trimmed.is_empty() => Some(dt.timestamp_millis()),
                        _ => {
                            return Some(ctx.err(
                                StatusCode::BAD_REQUEST,
                                "invalid_request",
                                "version must be a valid RFC3339 timestamp",
                            ));
                        }
                    }
                }
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "version must be a valid RFC3339 timestamp",
                    ));
                }
            };
            let actor = if ctx.actor.trim().is_empty() {
                "user".to_string()
            } else {
                ctx.actor.trim().to_string()
            };
            let pid_notify = project_id.clone();
            let res = run_db(ctx.db, move |db| {
                let decided_at = now_iso();
                let event = ItemEvent::SpecDecided {
                    decision: spec_decision,
                    by: actor,
                    feedback,
                    decided_at: decided_at.clone(),
                };
                db.decide_factory_item_spec_for_active_project(
                    &project_id,
                    &item_id,
                    expected_version_ms,
                    &event,
                    &decided_at,
                )
            })
            .await;
            Some(match res {
                Ok(v) => {
                    if let Some(sup) = ctx.state.factory_supervisor() {
                        sup.notify_project_if_tracked(&pid_notify);
                    }
                    project_response(aliases, ctx, StatusCode::OK, v)
                }
                Err(err) => ctx.db_error(err),
            })
        }
        "spot-check" => {
            let Ok(request) = serde_json::from_slice::<FactorySpotCheckRequest>(ctx.body) else {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Expected one spot-check verdict: looks_good or problem",
                ));
            };
            let (verdict, note, file_issue) = match request.decision() {
                Ok(decision) => decision,
                Err(message) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", message));
                }
            };
            let _filing = if file_issue {
                let lock = spot_check_issue_lock(ctx, &project_id, &item_id);
                match lock.try_lock_owned() {
                    Ok(guard) => Some(guard),
                    Err(_) => {
                        let pid = project_id.clone();
                        let iid = item_id.clone();
                        let check = run_db(ctx.db, move |db| db.get_factory_item(&pid, &iid)).await;
                        return Some(match check {
                            Err(err) => ctx.db_error(err),
                            Ok(_) => ctx.err(
                                StatusCode::CONFLICT,
                                "spot_check_not_pending",
                                "This item has no pending spot-check sample",
                            ),
                        });
                    }
                }
            } else {
                None
            };
            let preflight = if file_issue {
                let pid_repo = project_id.clone();
                let iid_repo = item_id.clone();
                let checked = run_db(ctx.db, move |db| {
                    let project = db.get_project(&pid_repo)?;
                    if project.archived_at.is_some() {
                        return Err(DbError::Conflict {
                            code: "project_archived",
                            message: "The project is archived".to_string(),
                        });
                    }
                    let repo = loop_task::resolve_project_repo(&project);
                    let pending = db.factory_spot_check_is_pending(&pid_repo, &iid_repo)?;
                    Ok(repo.filter(|_| pending))
                })
                .await;
                match checked {
                    Ok(Some(repo)) => {
                        let label = follow_ups::preflight_spot_check_label(&repo).await;
                        Some((repo, label))
                    }
                    Ok(None) => None,
                    Err(err) => return Some(ctx.db_error(err)),
                }
            } else {
                None
            };
            let note = note.map(str::to_owned);
            let res = run_db(ctx.db, move |db| {
                if file_issue {
                    let project = db.get_project(&project_id)?;
                    if project.archived_at.is_some() {
                        return Err(DbError::Conflict {
                            code: "project_archived",
                            message: "The project is archived".to_string(),
                        });
                    }
                    if let Some(repo) = loop_task::resolve_project_repo(&project) {
                        let issue_error = match preflight {
                            Some((checked_repo, Ok(()))) if checked_repo == repo => None,
                            Some((_, Err(err))) => Some(err),
                            _ => Some(follow_ups::SPOT_CHECK_PREFLIGHT_SKIPPED.to_string()),
                        };
                        if let Some(issue_error) = issue_error {
                            let item = db.record_factory_spot_check(
                                &project_id,
                                &item_id,
                                verdict,
                                note.as_deref(),
                            )?;
                            return Ok(SpotCheckSubmitOutcome::RecordedWithIssueError(
                                item,
                                issue_error,
                            ));
                        }
                        let reservation = db.record_factory_spot_check_and_reserve_issue(
                            &project_id,
                            &item_id,
                            note.as_deref(),
                        )?;
                        return Ok(SpotCheckSubmitOutcome::Reserved {
                            project_id,
                            item_id,
                            repo,
                            reservation,
                        });
                    }
                    let item = db.record_factory_spot_check(
                        &project_id,
                        &item_id,
                        verdict,
                        note.as_deref(),
                    )?;
                    return Ok(SpotCheckSubmitOutcome::RecordedWithoutRepo(item));
                }
                let item =
                    db.record_factory_spot_check(&project_id, &item_id, verdict, note.as_deref())?;
                Ok(SpotCheckSubmitOutcome::Recorded(item))
            })
            .await;
            Some(match res {
                Ok(SpotCheckSubmitOutcome::Reserved {
                    project_id,
                    item_id,
                    repo,
                    reservation,
                }) => {
                    follow_ups::publish_reserved_spot_check_issue(
                        project_id,
                        item_id,
                        repo,
                        reservation,
                        true,
                        aliases,
                        ctx,
                    )
                    .await
                }
                Ok(SpotCheckSubmitOutcome::RecordedWithIssueError(item, issue_error)) => {
                    follow_ups::spot_check_response(&item, Some(&issue_error), aliases, ctx)
                }
                Ok(SpotCheckSubmitOutcome::RecordedWithoutRepo(item)) => {
                    follow_ups::spot_check_response(
                        &item,
                        Some("Project has no GitHub repository configured"),
                        aliases,
                        ctx,
                    )
                }
                Ok(SpotCheckSubmitOutcome::Recorded(item)) => {
                    follow_ups::spot_check_response(&item, None, aliases, ctx)
                }
                Err(err) => ctx.db_error(err),
            })
        }
        "follow-ups/file" => {
            Some(follow_ups::handle_follow_up_file(project_id, item_id, aliases, ctx).await)
        }
        "follow-ups/dismiss" => {
            Some(follow_ups::handle_follow_up_dismiss(project_id, item_id, aliases, ctx).await)
        }
        "spot-check/file-issue" => {
            Some(follow_ups::handle_spot_check_file_issue(project_id, item_id, aliases, ctx).await)
        }
        _ => None,
    }
}

fn parse_work_type_wire(raw: &str) -> Option<WorkType> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "bug" => Some(WorkType::Bug),
        "feature" => Some(WorkType::Feature),
        "chore" => Some(WorkType::Chore),
        "docs" => Some(WorkType::Docs),
        "refactor" => Some(WorkType::Refactor),
        "security" => Some(WorkType::Security),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAdmitWorkKey {
    pub canonical_work_key: String,
    pub raw_work_key: String,
    pub repo: String,
    pub number: u64,
    pub is_issue: bool,
}

fn is_open_legacy_pr(val: Option<&Value>) -> bool {
    let Some(pr) = val.filter(|v| !v.is_null()) else {
        return false;
    };
    let Some(obj) = pr.as_object() else {
        return true;
    };
    if obj.get("merged").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    !obj.get("state")
        .and_then(Value::as_str)
        .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "closed" | "merged"))
}

fn validate_admit_stage(body: &Value) -> Result<(), (&'static str, &'static str)> {
    match body.get("stage") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if s.trim().eq_ignore_ascii_case("queued") => Ok(()),
        Some(_) => Err((
            "invalid_stage",
            "Admitting work only accepts stage 'queued'",
        )),
    }
}

fn parse_optional_admit_work_type(
    body: &Value,
) -> Result<Option<WorkType>, (&'static str, &'static str)> {
    match body.get("workType") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => parse_work_type_wire(s).map(Some).ok_or((
            "invalid_work_type",
            "Field 'workType' must be one of bug, feature, chore, docs, refactor, or security",
        )),
        Some(_) => Err((
            "invalid_work_type",
            "Field 'workType' must be a valid work type string",
        )),
    }
}

fn parse_optional_admit_title(
    body: &Value,
) -> Result<Option<String>, (&'static str, &'static str)> {
    match body.get("title") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(("invalid_title", "Field 'title' must be a non-empty string"));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(("invalid_title", "Field 'title' must be a non-empty string")),
    }
}

fn parse_optional_non_empty_str_field(
    body: &Value,
    keys: &[&str],
    err_code: &'static str,
    err_msg: &'static str,
) -> Result<Option<String>, (&'static str, &'static str)> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            if val.is_null() {
                continue;
            }
            let Some(raw) = val.as_str() else {
                return Err((err_code, err_msg));
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
                return Err((err_code, err_msg));
            }
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

fn parse_optional_labels(body: &Value) -> Result<Vec<String>, (&'static str, &'static str)> {
    match body.get("labels") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for entry in arr {
                let Some(s) = entry.as_str() else {
                    return Err((
                        "invalid_request",
                        "Field 'labels' must be an array of strings",
                    ));
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            Ok(out)
        }
        Some(_) => Err((
            "invalid_request",
            "Field 'labels' must be an array of strings",
        )),
    }
}

fn parse_optional_created_at(
    body: &Value,
) -> Result<Option<Timestamp>, (&'static str, &'static str)> {
    match body.get("createdAt") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().map(Some).ok_or((
            "invalid_request",
            "Field 'createdAt' must be an integer timestamp or RFC3339 string",
        )),
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s.trim())
            .map(|dt| Some(dt.timestamp()))
            .map_err(|_| {
                (
                    "invalid_request",
                    "Field 'createdAt' must be an integer timestamp or RFC3339 string",
                )
            }),
        Some(_) => Err((
            "invalid_request",
            "Field 'createdAt' must be an integer timestamp or RFC3339 string",
        )),
    }
}

fn parse_positive_issue_number(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok().filter(|n| *n > 0)
}

fn canonicalize_issue_number(
    raw_work_key: &str,
    number: u64,
    project_repo: Option<&RepoRef>,
) -> ParsedAdmitWorkKey {
    let (repo, canonical_work_key) = match project_repo {
        Some(r) => {
            let slug = r.slug();
            (slug.clone(), format!("issue:{slug}#{number}"))
        }
        None => ("local".to_string(), format!("issue:{number}")),
    };
    ParsedAdmitWorkKey {
        canonical_work_key,
        raw_work_key: raw_work_key.to_string(),
        repo,
        number,
        is_issue: true,
    }
}

pub fn parse_admit_work_key(
    raw: &str,
    project_repo: Option<&RepoRef>,
    item_id: &str,
) -> Result<ParsedAdmitWorkKey, (&'static str, &'static str)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err((
            "invalid_work_key",
            "Field 'workKey' must be a non-empty string",
        ));
    }
    if let Some(rest) = trimmed
        .get(..6)
        .filter(|prefix| prefix.eq_ignore_ascii_case("issue:"))
        .and_then(|_| trimmed.get(6..))
    {
        let rest = rest.trim();
        if let Some((repo_part, num_part)) = rest.split_once('#') {
            let Ok(parsed_repo) = RepoRef::parse(repo_part) else {
                return Err((
                    "invalid_work_key",
                    "Issue workKey must use issue:<owner>/<repo>#<number> or issue:<number>",
                ));
            };
            let Some(number) = parse_positive_issue_number(num_part.trim()) else {
                return Err((
                    "invalid_work_key",
                    "Issue workKey must contain a positive issue number",
                ));
            };
            let parsed_slug = parsed_repo.slug();
            let slug = match project_repo {
                Some(proj_repo) => {
                    let proj_slug = proj_repo.slug();
                    if !parsed_slug.eq_ignore_ascii_case(&proj_slug) {
                        return Err((
                            "invalid_work_key",
                            "Issue workKey repository does not match project repository",
                        ));
                    }
                    proj_slug
                }
                None => parsed_slug.to_ascii_lowercase(),
            };
            return Ok(ParsedAdmitWorkKey {
                canonical_work_key: format!("issue:{slug}#{number}"),
                raw_work_key: trimmed.to_string(),
                repo: slug,
                number,
                is_issue: true,
            });
        }
        let Some(number) = parse_positive_issue_number(rest) else {
            return Err((
                "invalid_work_key",
                "Issue workKey must be issue:<number> or issue:<owner>/<repo>#<number> with a positive issue number",
            ));
        };
        return Ok(canonicalize_issue_number(trimmed, number, project_repo));
    }
    if let Some(digits) = trimmed.strip_prefix('#')
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        let Some(number) = parse_positive_issue_number(digits) else {
            return Err((
                "invalid_work_key",
                "Issue workKey must contain a positive issue number",
            ));
        };
        return Ok(canonicalize_issue_number(trimmed, number, project_repo));
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let Some(number) = parse_positive_issue_number(trimmed) else {
            return Err((
                "invalid_work_key",
                "Issue workKey must contain a positive issue number",
            ));
        };
        return Ok(canonicalize_issue_number(trimmed, number, project_repo));
    }
    Ok(ParsedAdmitWorkKey {
        canonical_work_key: trimmed.to_string(),
        raw_work_key: trimmed.to_string(),
        repo: "local".to_string(),
        number: synthetic_manual_issue_number(item_id),
        is_issue: false,
    })
}

fn synthetic_manual_issue_number(seed: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in seed.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    1_000_000_000 + (hash % 8_000_000_000)
}

const SCORECARD_GIT_TIMEOUT: Duration = Duration::from_secs(10);
const SCORECARD_GIT_LOG_LIMIT: usize = 5000;

async fn handle_project_scorecard_get(
    project_id: String,
    days: i64,
    aliases: &Registry,
    ctx: &FactoryRouteContext<'_>,
) -> Response<Full<Bytes>> {
    let pid_lookup = project_id.clone();
    let lookup = match run_db(ctx.db, move |db| {
        let project = match db.get_project(&pid_lookup) {
            Ok(proj) => Some(proj),
            Err(DbError::NotFound { .. }) => None,
            Err(err) => return Err(err),
        };
        let merge_targets = db.factory_scorecard_merge_targets(&pid_lookup, days)?;
        Ok((project, merge_targets))
    })
    .await
    {
        Ok(res) => res,
        Err(err) => return ctx.db_error(err),
    };
    let (project, merge_targets) = lookup;
    let revert_scan = match project {
        Some(ref proj) => {
            scan_local_git_reverts_for_merges(
                Path::new(&proj.path),
                proj.default_branch.as_deref(),
                days,
                &merge_targets,
                SCORECARD_GIT_LOG_LIMIT,
                SCORECARD_GIT_TIMEOUT,
            )
            .await
        }
        None => FactoryRevertScan::unavailable("project_not_found"),
    };
    let res = run_db(ctx.db, move |db| {
        db.factory_scorecard_with_reverts(&project_id, days, &revert_scan)
    })
    .await;
    match res {
        Ok(v) => project_response(aliases, ctx, StatusCode::OK, v),
        Err(err) => ctx.db_error(err),
    }
}

async fn run_scorecard_git_ro(
    repo_path: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<std::process::Output, &'static str> {
    let mut cmd = crate::git_env::git_tokio_command();
    strip_publish_credential_env(&mut cmd);
    cmd.arg("--no-pager")
        .arg("-C")
        .arg(repo_path)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            "git_not_found"
        } else {
            "git_spawn_failed"
        }
    })?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(_)) => Err("git_wait_failed"),
        Err(_) => Err("git_timed_out"),
    }
}

async fn resolve_scorecard_repo_head(
    repo_path: &Path,
    default_branch: Option<&str>,
    timeout: Duration,
) -> Result<String, FactoryRevertScan> {
    if !repo_path.is_dir() {
        return Err(FactoryRevertScan::unavailable("repo_missing"));
    }
    let work_tree_out =
        run_scorecard_git_ro(repo_path, &["rev-parse", "--is-inside-work-tree"], timeout)
            .await
            .map_err(FactoryRevertScan::unavailable)?;
    if !work_tree_out.status.success() {
        return Err(FactoryRevertScan::unavailable("not_a_git_repo"));
    }

    let explicit_branch = default_branch.map(str::trim).filter(|s| !s.is_empty());
    let target_ref = match explicit_branch {
        Some(branch) => af_port::validate_git_ref(branch, "default_branch")
            .map_err(|_| FactoryRevertScan::unavailable("invalid_default_branch"))?,
        None => "HEAD".to_string(),
    };

    let verify_spec = format!("{target_ref}^{{commit}}");
    let verify_out =
        run_scorecard_git_ro(repo_path, &["rev-parse", "--verify", &verify_spec], timeout)
            .await
            .map_err(FactoryRevertScan::unavailable)?;
    if !verify_out.status.success() {
        if explicit_branch.is_some() {
            let head_out = run_scorecard_git_ro(
                repo_path,
                &["rev-parse", "--verify", "HEAD^{commit}"],
                timeout,
            )
            .await
            .map_err(FactoryRevertScan::unavailable)?;
            if head_out.status.success() {
                return Err(FactoryRevertScan::unavailable("default_branch_not_found"));
            }
        }
        let sym_out =
            run_scorecard_git_ro(repo_path, &["symbolic-ref", "--quiet", "HEAD"], timeout)
                .await
                .map_err(FactoryRevertScan::unavailable)?;
        if sym_out.status.success() {
            return Err(FactoryRevertScan::empty("no_commits"));
        }
        return Err(FactoryRevertScan::unavailable("head_unavailable"));
    }

    let verified_sha = String::from_utf8_lossy(&verify_out.stdout)
        .trim()
        .to_string();
    if !af_port::is_valid_commit_sha(&verified_sha) {
        return Err(FactoryRevertScan::unavailable("invalid_verified_sha"));
    }
    Ok(verified_sha)
}

async fn resolve_merge_commit_timestamp(
    repo_path: &Path,
    raw_sha: &str,
    timeout: Duration,
) -> Result<(String, String, i64), &'static str> {
    let clean_sha = raw_sha.trim();
    if !(7..=40).contains(&clean_sha.len()) || !clean_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("merge_timestamp_unknown");
    }
    let spec = format!("{clean_sha}^{{commit}}");
    let rev_out = run_scorecard_git_ro(repo_path, &["rev-parse", "--verify", &spec], timeout)
        .await
        .map_err(|_| "merge_timestamp_unknown")?;
    if !rev_out.status.success() {
        return Err("merge_timestamp_unknown");
    }
    let full_sha = String::from_utf8_lossy(&rev_out.stdout).trim().to_string();
    if !af_port::is_valid_commit_sha(&full_sha) {
        return Err("merge_timestamp_unknown");
    }
    let ts_out = run_scorecard_git_ro(
        repo_path,
        &["show", "-s", "--format=%ct", &full_sha, "--"],
        timeout,
    )
    .await
    .map_err(|_| "merge_timestamp_unknown")?;
    if !ts_out.status.success() {
        return Err("merge_timestamp_unknown");
    }
    let ts = String::from_utf8_lossy(&ts_out.stdout)
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or("merge_timestamp_unknown")?;
    Ok((
        clean_sha.to_ascii_lowercase(),
        full_sha.to_ascii_lowercase(),
        ts,
    ))
}

async fn default_branch_landed_commits(
    repo_path: &Path,
    verified_sha: &str,
    timeout: Duration,
) -> Result<HashSet<String>, &'static str> {
    let out = run_scorecard_git_ro(
        repo_path,
        &["rev-list", "--first-parent", verified_sha, "--"],
        timeout,
    )
    .await?;
    if !out.status.success() {
        return Err("git_log_failed");
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_ascii_lowercase)
        .collect())
}

async fn scan_git_log_reverts_from_head(
    repo_path: &Path,
    verified_sha: &str,
    since_ts: i64,
    max_commits: usize,
    timeout: Duration,
) -> FactoryRevertScan {
    let effective_since_ts = since_ts.max(0);
    let since_arg = format!("--since=@{effective_since_ts} +0000");
    let max_arg = format!("--max-count={}", max_commits.saturating_add(1));
    let log_out = match run_scorecard_git_ro(
        repo_path,
        &[
            "log",
            verified_sha,
            &since_arg,
            &max_arg,
            "--format=%H%x1f%ct%x1f%B%x1e",
            "--",
        ],
        timeout,
    )
    .await
    {
        Ok(out) => out,
        Err(reason) => return FactoryRevertScan::unavailable(reason),
    };
    if !log_out.status.success() {
        return FactoryRevertScan::unavailable("git_log_failed");
    }
    let stdout = String::from_utf8_lossy(&log_out.stdout);
    let (reverts, scanned_commits) = parse_git_log_reverts(&stdout);
    if scanned_commits > max_commits {
        return FactoryRevertScan::unavailable("git_log_truncated");
    }
    FactoryRevertScan::ok_since(reverts, scanned_commits, effective_since_ts)
}

pub(crate) async fn scan_local_git_reverts_for_merges(
    repo_path: &Path,
    default_branch: Option<&str>,
    days: i64,
    merge_targets: &[String],
    max_commits: usize,
    timeout: Duration,
) -> FactoryRevertScan {
    let verified_sha = match resolve_scorecard_repo_head(repo_path, default_branch, timeout).await {
        Ok(sha) => sha,
        Err(scan) => {
            if scan.available && scan.reason == "no_commits" && !merge_targets.is_empty() {
                return FactoryRevertScan::unavailable("merge_timestamp_unknown");
            }
            return scan;
        }
    };
    let landed_commits = if merge_targets.is_empty() {
        HashSet::new()
    } else {
        match default_branch_landed_commits(repo_path, &verified_sha, timeout).await {
            Ok(commits) => commits,
            Err(reason) => return FactoryRevertScan::unavailable(reason),
        }
    };
    let mut merge_commit_timestamps: BTreeMap<String, i64> = BTreeMap::new();
    let mut earliest_merge_ts: Option<i64> = None;
    for raw_sha in merge_targets {
        let Ok((short_norm, full_norm, ts)) =
            resolve_merge_commit_timestamp(repo_path, raw_sha, timeout).await
        else {
            return FactoryRevertScan::unavailable("merge_timestamp_unknown");
        };
        if !landed_commits.contains(&full_norm) {
            return FactoryRevertScan::unavailable("merge_timestamp_unknown");
        }
        merge_commit_timestamps.insert(short_norm, ts);
        merge_commit_timestamps.insert(full_norm, ts);
        earliest_merge_ts = Some(earliest_merge_ts.map_or(ts, |cur| cur.min(ts)));
    }
    let clamped_days = days.clamp(1, 365);
    let default_since_ts = (chrono::Utc::now()
        - chrono::Duration::days(clamped_days.max(14).saturating_add(1)))
    .timestamp();
    let scan_since_ts = match earliest_merge_ts {
        Some(ts) => default_since_ts.min(ts.saturating_sub(60)),
        None => default_since_ts,
    };
    let scan = scan_git_log_reverts_from_head(
        repo_path,
        &verified_sha,
        scan_since_ts,
        max_commits,
        timeout,
    )
    .await;
    if !scan.available {
        return scan;
    }
    scan.with_merge_timestamps(merge_commit_timestamps)
}

#[cfg(test)]
pub(crate) async fn scan_local_git_reverts_since(
    repo_path: &Path,
    default_branch: Option<&str>,
    since_ts: i64,
    max_commits: usize,
    timeout: Duration,
) -> FactoryRevertScan {
    let verified_sha = match resolve_scorecard_repo_head(repo_path, default_branch, timeout).await {
        Ok(sha) => sha,
        Err(scan) => return scan,
    };
    scan_git_log_reverts_from_head(repo_path, &verified_sha, since_ts, max_commits, timeout).await
}

pub(crate) fn parse_git_log_reverts(raw: &str) -> (Vec<RevertCommit>, usize) {
    let mut reverts = Vec::new();
    let mut scanned_commits = 0usize;
    for record in raw.split('\x1e') {
        let trimmed = record.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(3, '\x1f');
        let Some(_commit_sha) = parts.next() else {
            continue;
        };
        let Some(ts_str) = parts.next() else {
            continue;
        };
        let Some(body) = parts.next() else {
            continue;
        };
        let Ok(reverted_at) = ts_str.trim().parse::<i64>() else {
            continue;
        };
        scanned_commits = scanned_commits.saturating_add(1);
        for reverted_sha in parse_reverted_shas_from_commit_message(body) {
            reverts.push(RevertCommit {
                reverted_sha,
                reverted_at,
            });
        }
    }
    (reverts, scanned_commits)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use af_desk_db::factory::FactoryRevertScan;

    use super::{
        SCORECARD_GIT_LOG_LIMIT, health_address, parse_git_log_reverts,
        scan_local_git_reverts_for_merges, scan_local_git_reverts_since,
    };

    #[test]
    fn only_a_public_https_address_can_be_registered() {
        for address in [
            "https://shop.example.com/health",
            "https://shop.example.com:8443/health?full=1",
            "https://93.184.215.14/health",
        ] {
            assert!(health_address(address).is_ok(), "{address}");
        }
        for address in [
            "",
            "shop.example.com/health",
            "http://shop.example.com/health",
            "https://user:secret@shop.example.com/health",
            "https://localhost/health",
            "https://shop.local/health",
            "https://shop.tail1234.ts.net/health",
            "https://127.0.0.1/health",
            "https://10.0.0.5/health",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/health",
            "https://[::1]/health",
            "https://[fd00::1]/health",
            "https://[::ffff:192.168.0.1]/health",
        ] {
            assert!(health_address(address).is_err(), "{address}");
        }
    }

    async fn scan_local_git_reverts(
        repo_path: &Path,
        default_branch: Option<&str>,
        window_days: i64,
        timeout: Duration,
    ) -> FactoryRevertScan {
        let clamped_days = window_days.clamp(1, 365);
        let lookback_days = clamped_days.max(14).saturating_add(1);
        let since_ts = (chrono::Utc::now() - chrono::Duration::days(lookback_days)).timestamp();
        scan_local_git_reverts_since(
            repo_path,
            default_branch,
            since_ts,
            SCORECARD_GIT_LOG_LIMIT,
            timeout,
        )
        .await
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-factory-scorecard-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn run_git_with_env(dir: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> String {
        let mut isolated = Vec::with_capacity(args.len() + 4);
        isolated.extend(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"]);
        isolated.extend(args.iter().copied());
        let mut cmd = crate::git_env::git_std_command();
        cmd.args(&isolated)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn run_git(dir: &Path, args: &[&str]) -> String {
        run_git_with_env(dir, args, &[])
    }

    #[tokio::test]
    async fn scan_local_git_reverts_detects_reverts_and_fails_closed_when_repo_missing() {
        let root = unique_temp_dir("git-scan");
        let missing = root.join("does-not-exist");
        let missing_scan =
            scan_local_git_reverts(&missing, None, 30, Duration::from_secs(20)).await;
        assert!(!missing_scan.available);
        assert_eq!(missing_scan.reason, "repo_missing");

        let plain_dir = root.join("not-git");
        fs::create_dir_all(&plain_dir).expect("mkdir plain");
        let not_git_scan =
            scan_local_git_reverts(&plain_dir, None, 30, Duration::from_secs(20)).await;
        assert!(!not_git_scan.available);
        assert_eq!(not_git_scan.reason, "not_a_git_repo");

        let empty_repo = root.join("empty-repo");
        fs::create_dir_all(&empty_repo).expect("mkdir empty");
        run_git(&empty_repo, &["init", "-b", "main"]);
        let empty_scan =
            scan_local_git_reverts(&empty_repo, Some("main"), 30, Duration::from_secs(20)).await;
        assert!(empty_scan.available);
        assert_eq!(empty_scan.reason, "no_commits");
        assert!(empty_scan.reverts.is_empty());

        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["config", "user.name", "Fixture Author"]);
        run_git(&repo, &["config", "user.email", "fixture@example.invalid"]);
        fs::write(repo.join("f.txt"), "v1\n").expect("write v1");
        run_git(&repo, &["add", "f.txt"]);
        run_git(&repo, &["commit", "-m", "feat: add feature"]);
        let merge_sha = run_git(&repo, &["rev-parse", "HEAD"]);
        run_git(&repo, &["revert", "--no-edit", &merge_sha]);

        let ok_scan =
            scan_local_git_reverts(&repo, Some("main"), 30, Duration::from_secs(20)).await;
        assert!(ok_scan.available);
        assert_eq!(ok_scan.reason, "ok");
        assert_eq!(ok_scan.scanned_commits, 2);
        assert_eq!(ok_scan.reverts.len(), 1);
        assert_eq!(ok_scan.reverts[0].reverted_sha, merge_sha);

        let missing_branch_scan = scan_local_git_reverts(
            &repo,
            Some("nonexistent-branch"),
            30,
            Duration::from_secs(20),
        )
        .await;
        assert!(!missing_branch_scan.available);
        assert_eq!(missing_branch_scan.reason, "default_branch_not_found");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_git_log_reverts_handles_valid_and_malformed_records() {
        let sample = "aaaa\x1f1700000100\x1fRevert \"feat\"\n\nThis reverts commit 1234567890abcdef.\n\x1ebad\x1fnot-a-ts\x1fbody\n\x1e";
        let (reverts, count) = parse_git_log_reverts(sample);
        assert_eq!(count, 1);
        assert_eq!(reverts.len(), 1);
        assert_eq!(reverts[0].reverted_sha, "1234567890abcdef");
        assert_eq!(reverts[0].reverted_at, 1_700_000_100);
    }

    #[tokio::test]
    async fn scan_local_git_reverts_handles_merge_revert_branch_file_ambiguity_and_truncation() {
        let root = unique_temp_dir("merge-ambig-trunc");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["config", "user.name", "Fixture Author"]);
        run_git(&repo, &["config", "user.email", "fixture@example.invalid"]);

        fs::write(repo.join("main"), "file named main\n").expect("write ambiguous file");
        run_git(&repo, &["add", "main"]);
        run_git(&repo, &["commit", "-m", "chore: base"]);

        run_git(&repo, &["checkout", "-b", "feat/pr-1"]);
        fs::write(repo.join("pr.txt"), "pr change\n").expect("write pr");
        run_git(&repo, &["add", "pr.txt"]);
        run_git(&repo, &["commit", "-m", "feat: pr work"]);

        run_git(&repo, &["checkout", "main"]);
        run_git(
            &repo,
            &[
                "merge",
                "--no-ff",
                "feat/pr-1",
                "-m",
                "Merge pull request #1 from feat/pr-1",
            ],
        );
        let merge_sha = run_git(&repo, &["rev-parse", "HEAD"]);
        run_git(&repo, &["revert", "-m", "1", "--no-edit", &merge_sha]);

        let ok_scan =
            scan_local_git_reverts(&repo, Some("main"), 30, Duration::from_secs(20)).await;
        assert!(ok_scan.available, "reason={}", ok_scan.reason);
        assert_eq!(ok_scan.reason, "ok");
        assert_eq!(ok_scan.reverts.len(), 1);
        assert_eq!(ok_scan.reverts[0].reverted_sha, merge_sha);

        let truncated =
            scan_local_git_reverts_since(&repo, Some("main"), 0, 2, Duration::from_secs(20)).await;
        assert!(!truncated.available);
        assert_eq!(truncated.reason, "git_log_truncated");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn merge_scan_accepts_landed_commit_and_rejects_stored_pr_head_for_every_merge_method() {
        let root = unique_temp_dir("merge-methods");
        let committer = [("GIT_COMMITTER_NAME", "Merge Button")];
        type MergeMethodCase<'a> = (&'a str, &'a [&'a [&'a str]], &'a [&'a str]);
        let methods: [MergeMethodCase; 3] = [
            (
                "squash",
                &[
                    &["merge", "--squash", "feat/pr"],
                    &["commit", "-m", "feat: squashed"],
                ],
                &["revert", "--no-edit"],
            ),
            (
                "merge",
                &[&["merge", "--no-ff", "feat/pr", "-m", "Merge pull request #1"]],
                &["revert", "-m", "1", "--no-edit"],
            ),
            (
                "rebase",
                &[&["cherry-pick", "feat/pr"]],
                &["revert", "--no-edit"],
            ),
        ];
        for (method, land, revert) in methods {
            let repo = root.join(method);
            fs::create_dir_all(&repo).expect("mkdir repo");
            run_git(&repo, &["init", "-b", "main"]);
            run_git(&repo, &["config", "user.name", "Fixture Author"]);
            run_git(&repo, &["config", "user.email", "fixture@example.invalid"]);
            run_git(&repo, &["commit", "--allow-empty", "-m", "chore: base"]);
            run_git(&repo, &["checkout", "-b", "feat/pr"]);
            fs::write(repo.join("pr.txt"), "pr change\n").expect("write pr");
            run_git(&repo, &["add", "pr.txt"]);
            run_git(&repo, &["commit", "-m", "feat: pr work"]);
            let head = run_git(&repo, &["rev-parse", "HEAD"]);
            run_git(&repo, &["checkout", "main"]);
            for args in land {
                run_git_with_env(&repo, args, &committer);
            }
            let landed = run_git(&repo, &["rev-parse", "HEAD"]);
            assert_ne!(landed, head, "{method}");
            run_git(&repo, &[revert, &[landed.as_str()]].concat());

            let scan = |sha: &str| {
                let targets = [sha.to_string()];
                let repo = repo.clone();
                async move {
                    scan_local_git_reverts_for_merges(
                        &repo,
                        Some("main"),
                        30,
                        &targets,
                        SCORECARD_GIT_LOG_LIMIT,
                        Duration::from_secs(20),
                    )
                    .await
                }
            };
            let accepted = scan(&landed).await;
            assert!(accepted.available, "{method}: {}", accepted.reason);
            assert_eq!(accepted.reverts.len(), 1, "{method}");
            assert_eq!(accepted.reverts[0].reverted_sha, landed, "{method}");
            assert!(accepted.merge_commit_timestamp(&landed).is_some());

            let rejected = scan(&head).await;
            assert!(!rejected.available, "{method}");
            assert_eq!(rejected.reason, "merge_timestamp_unknown", "{method}");
            assert_eq!(rejected.merge_commit_timestamp(&head), None, "{method}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn scan_local_git_reverts_treats_small_since_ts_as_utc_epoch_not_day_of_month() {
        let root = unique_temp_dir("since-utc-epoch");
        let repo = root.join("repo");
        fs::create_dir_all(&repo).expect("mkdir repo");
        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["config", "user.name", "Fixture Author"]);
        run_git(&repo, &["config", "user.email", "fixture@example.invalid"]);

        let old_date = [
            ("GIT_AUTHOR_DATE", "@1000000000 +0000"),
            ("GIT_COMMITTER_DATE", "@1000000000 +0000"),
        ];
        fs::write(repo.join("f.txt"), "base\n").expect("write");
        run_git(&repo, &["add", "f.txt"]);
        run_git_with_env(&repo, &["commit", "-m", "feat: historical"], &old_date);
        let merge_sha = run_git(&repo, &["rev-parse", "HEAD"]);

        run_git_with_env(&repo, &["revert", "--no-edit", &merge_sha], &old_date);

        let scan =
            scan_local_git_reverts_since(&repo, Some("main"), 1, 10, Duration::from_secs(20)).await;
        assert!(scan.available, "reason={}", scan.reason);
        assert_eq!(scan.scanned_commits, 2);
        assert_eq!(scan.reverts.len(), 1);
        assert_eq!(scan.reverts[0].reverted_sha, merge_sha);
        assert_eq!(scan.scanned_since_ts, Some(1));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn global_kill_switch_stop_reaches_supervisor_when_origin_unknown_without_claiming_save()
    {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use af_factory_core::{LoopPhase, StopReason};
        use http::StatusCode;
        use http_body_util::BodyExt;
        use serde_json::{Value, json};
        use tokio::sync::watch;

        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::factory::loop_task::{
            FactoryLoopConfig, FactoryPorts, FactorySupervisor, PassTrigger,
        };
        use crate::factory::ports::{FakeAf, FakeClock, FakeGithub, FakeInbox};
        use crate::http_primitives::RouteRequest;
        use crate::runtime_state::{BotRuntimeState, ExecEnvState};
        use crate::session_state::SessionRuntimeState;
        use crate::routes_wave0::HostRuntimeState;

        let root = unique_temp_dir("global-ks-unknown-origin");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
        let settings_path = data_dir.join("settings.json");
        let initial_settings = json!({
            "version": 1,
            "factory": { "enabled": true }
        })
        .to_string();
        fs::write(&settings_path, &initial_settings).expect("seed settings");

        let db = Arc::new(
            DeskDb::open_without_install_origin_init(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db without origin"),
        );
        let (proj, _) = db
            .create_project(&json!({
                "name": "KillSwitchUnit",
                "path": repo_dir,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            }))
            .expect("create project");
        let now = 1_764_892_800;
        db.set_project_factory_mode_at(
            &proj.id,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "trustedAuthors": ["teammate"] })),
            now,
        )
        .expect("set software_factory");

        let host_state = HostRuntimeState::new(HostMode::Normal);
        let realtime = Arc::new(Batch4State::default());
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let supervisor = FactorySupervisor::new(
            Arc::clone(&db),
            data_dir.clone(),
            host_state.mode_handle(),
            Arc::clone(&realtime),
            FactoryPorts {
                github: Arc::new(FakeGithub::new("maintainer")),
                af: Arc::new(FakeAf::new()),
                clock: Arc::new(FakeClock::new(now)),
                inbox: Arc::new(FakeInbox::new()),
            },
            FactoryLoopConfig {
                spawn_background_tasks: false,
                ..FactoryLoopConfig::default()
            },
            shutdown_rx,
        );
        struct Host {
            supervisor: Arc<FactorySupervisor>,
            sessions: Arc<SessionRuntimeState>,
        }

        impl super::FactoryHost for Host {
            fn factory_supervisor(&self) -> Option<Arc<FactorySupervisor>> {
                Some(Arc::clone(&self.supervisor))
            }

            fn card_commit_lock(&self, _: &str, _: &str) -> Arc<tokio::sync::Mutex<()>> {
                unreachable!("stop does not commit cards")
            }

            fn session_state(&self) -> &Arc<SessionRuntimeState> {
                &self.sessions
            }
        }

        let bot = Arc::new(BotRuntimeState::new(Arc::new(ExecEnvState::default())));
        let host = Host {
            supervisor: Arc::clone(&supervisor),
            sessions: Arc::new(SessionRuntimeState::new(bot)),
        };

        let stop_body = serde_json::to_vec(&json!({ "active": true })).expect("stop body");
        let stop_ctx = super::FactoryRouteContext {
            request: RouteRequest {
                db: &db,
                realtime: &realtime,
                data_dir: &data_dir,
                host_state: &host_state,
                actor: "local",
                body: &stop_body,
                raw_query: None,
                csp_host: None,
                skip_csp: true,
            },
            state: &host,
        };
        let stop_resp = super::handle_global_kill_switch_post(&stop_ctx).await;
        assert_eq!(stop_resp.status(), StatusCode::CONFLICT);
        let stop_json: Value = serde_json::from_slice(
            &stop_resp
                .into_body()
                .collect()
                .await
                .expect("collect stop body")
                .to_bytes(),
        )
        .expect("stop json");
        assert_eq!(stop_json["error"]["code"], json!("install_origin_unknown"));
        assert_eq!(
            fs::read_to_string(&settings_path).expect("read settings"),
            initial_settings
        );

        let stopped_report = supervisor
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("run pass while stopped");
        assert_eq!(stopped_report.phase, LoopPhase::Stopped);
        assert_eq!(
            stopped_report.stop_reason,
            Some(StopReason::GlobalKillSwitch)
        );

        let resume_body = serde_json::to_vec(&json!({ "active": false, "expectedRevision": 0 }))
            .expect("resume body");
        let resume_ctx = super::FactoryRouteContext {
            request: RouteRequest {
                db: &db,
                realtime: &realtime,
                data_dir: &data_dir,
                host_state: &host_state,
                actor: "local",
                body: &resume_body,
                raw_query: None,
                csp_host: None,
                skip_csp: true,
            },
            state: &host,
        };
        let resume_resp = super::handle_global_kill_switch_post(&resume_ctx).await;
        assert_eq!(resume_resp.status(), StatusCode::CONFLICT);
        let still_stopped = supervisor
            .run_pass(&proj.id, PassTrigger::Tick)
            .await
            .expect("run pass after failed resume");
        assert_eq!(still_stopped.phase, LoopPhase::Stopped);
        assert_eq!(
            still_stopped.stop_reason,
            Some(StopReason::GlobalKillSwitch)
        );

        let _ = fs::remove_dir_all(&root);
    }
}
