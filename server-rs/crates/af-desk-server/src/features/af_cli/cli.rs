use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::bot_policy::AutonomyLevel;
use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{DeskDb, ProjectionReader, normalize_autonomy_level};
use af_redact::{
    SecretVerdict, inspect_text_for_persistence, is_sensitive_json_key,
    redact_sensitive_text_untruncated, redact_text_secrets_untruncated_json, redacted_marker,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::cli_capabilities::{EffortMaxSyntax, StageModelSyntax};
use super::grade_d_model_preset::{
    GradeDExecResolution, GradeDModelSpec, GradeDPresetError,
    build_grade_d_exec_args_with_passthrough, is_class_b_off,
};
use super::start_model::{
    StartModelArgs, codex_managed_start_refusal, is_valid_managed_worker_model_name,
    requested_start_model, select_start_model,
};
use super::worker_autonomy::capped_worker_preset;
use crate::capability::FeatureSupport;
use crate::features::read_api::registry::Registry;
use crate::mobile_project_scope::ForeignOwners;
use crate::policy_shadow::TurnProvenance;
use crate::providers::SupportedProvider;
use crate::publish_credential::{
    PublishCredentialHandle, strip_publish_credential_env_with_isolation,
};
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const AF_READ_TIMEOUT: Duration = Duration::from_secs(10);
const AF_WRITE_TIMEOUT: Duration = Duration::from_secs(60);
const AF_LONG_WRITE_TIMEOUT: Duration = Duration::from_secs(600);
const STATE_ROOT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const AF_KILL_GRACE: Duration = Duration::from_secs(2);
const AF_CALLS_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

struct AfAuditLogState {
    last_seq: u64,
    last_len: u64,
}

static AF_CALLS_LOG_STATE: OnceLock<Mutex<HashMap<PathBuf, AfAuditLogState>>> = OnceLock::new();
static DESK_HOST_IDS: OnceLock<Mutex<HashMap<(PathBuf, PathBuf), String>>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfCallKind {
    Read,
    Write,
}

impl AfCallKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AfInvokeOptions<'a> {
    pub home_dir: &'a Path,
    pub cwd: &'a Path,
    pub argv: &'a [String],
    pub kind: AfCallKind,
    pub human: bool,
    pub timeout_override: Option<Duration>,
    pub kill_grace_override: Option<Duration>,
    pub state_root_override: Option<&'a Path>,
    pub publish_credential: Option<&'a PublishCredentialHandle>,
}

fn handle_attach_retry(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let field = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    let (Some(project), Some(card)) = (field("project"), field("card")) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "project and card are required",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let attach = ctx
        .server_state
        .as_deref()
        .and_then(|state| state.af_attach.clone())
        .filter(|attach| attach.attach_status().running);
    let Some(attach) = attach else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "attach_loop_not_running",
            "The attach loop is not running on this server.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let cleared: Vec<&str> = attach
        .retry_card(&project, &card)
        .into_iter()
        .map(|c| c.as_str())
        .collect();
    json_response_opts(
        StatusCode::OK,
        &json!({ "ok": true, "cleared": cleared }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(super) fn ctx_publish_credential<'a>(
    ctx: &'a Batch2Context<'_>,
) -> Option<&'a PublishCredentialHandle> {
    ctx.server_state
        .as_deref()
        .and_then(|state| state.publish_credential.as_deref())
}

#[derive(Debug, Clone)]
pub struct AfInvokeResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub exe: String,
}

#[derive(Debug, Clone)]
pub struct AfInvokeError {
    pub code: &'static str,
    pub message: String,
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/af/diagnostics" && *method == Method::GET {
        let (enabled, mut traces) = match ctx.state.diagnostics.lock() {
            Ok(guard) => (guard.enabled, guard.traces.clone()),
            Err(_) => (false, Vec::new()),
        };
        let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
        if scope.is_restricted() {
            let visible = run_db(ctx.db, move |db| {
                let aliases = Registry::aliases(db)?;
                ForeignOwners::new(db, &aliases, &scope).retain(&mut traces)?;
                Ok(traces)
            })
            .await;
            traces = match visible {
                Ok(traces) => traces,
                Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
            };
        }
        let traces: Vec<Value> = traces
            .iter()
            .map(|trace| sanitize_diagnostic_trace_for_output(trace, ctx.install_token))
            .collect();
        let payload = json!({ "enabled": enabled, "traces": traces });
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/toggle" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let enabled = body
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            guard.enabled = enabled;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "enabled": enabled }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/render" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let sanitized_body = sanitize_diagnostic_json(&body, ctx.install_token);
        let trace = json!({
            "id": new_uuid(),
            "ts": now_iso(),
            "payload": sanitized_body,
        });
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            if guard.traces.len() >= 200 {
                guard.traces.remove(0);
            }
            guard.traces.push(trace.clone());
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "trace": trace }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/compare" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let cwd = resolve_af_project_cwd(ctx.data_dir, project_id)
            .unwrap_or_else(|| ctx.data_dir.to_path_buf());
        let res = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &["status".to_string(), "--board".to_string()],
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: ctx_publish_credential(ctx),
        })
        .await;
        return Some(af_result_response(res, ctx));
    }

    if path == "/af/attach/retry" && *method == Method::POST {
        return Some(handle_attach_retry(ctx));
    }

    if path == "/af/compositions" || path.starts_with("/af/compositions/") {
        return super::compositions::handle(method, path, ctx).await;
    }

    if path == "/af/incidents" && *method == Method::GET {
        return Some(super::incidents::handle_get_incidents(ctx).await);
    }

    if let Some(draft_id) = path.strip_prefix("/af/incidents/drafts/")
        && *method == Method::GET
    {
        return Some(super::incidents::handle_get_draft(ctx, draft_id).await);
    }

    if let Some(action) = path.strip_prefix("/af/incidents/")
        && *method == Method::POST
        && matches!(
            action,
            "report"
                | "forward-diagnostic"
                | "reassign"
                | "merge"
                | "split"
                | "link"
                | "publish-config"
                | "approve"
                | "publish"
                | "evaluate-reopen"
                | "tracking"
        )
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        return Some(super::incidents::handle_post_incident_action(
            ctx, action, &body,
        ));
    }

    if path == "/af/retro/proposals" || path == "/af/retro/incident-cohort" {
        return crate::self_improvement::handle_af_retro_route(method, path, ctx).await;
    }

    if let Some(op) = path.strip_prefix("/af/")
        && *method == Method::POST
        && !op.is_empty()
        && !op.contains('/')
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if op == "act" {
            return Some(handle_af_act(ctx, &body).await);
        }
        if op == "gc" {
            return Some(super::gc::handle(ctx, &body).await);
        }
        let discovery = ctx.model_discovery.cloned();
        let data_dir = ctx.data_dir.to_path_buf();
        let resolve = move |provider: SupportedProvider, id: &str| {
            discovery
                .as_ref()
                .and_then(|cache| cache.cached_resolved_model_id(&data_dir, provider, id))
        };
        let (mut argv, needs_project) = match build_screen_af_op_argv(op, &body, &resolve) {
            Ok(Some(v)) => v,
            Ok(None) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    "unknown_af_op",
                    &format!("Unsupported af operation: {op}"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            Err((code, message)) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    code,
                    &message,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let cwd = if needs_project {
            let pid = body.get("project").and_then(Value::as_str).unwrap_or("");
            if op == "start" && !pid.is_empty() {
                match super::review::resolve_start_project(pid.trim(), ctx).await {
                    Ok((_, root)) => root,
                    Err(resp) => return Some(resp),
                }
            } else if op == "reconcile" {
                match resolve_reconcile_cwd(ctx.data_dir, &mut argv) {
                    Some(p) => p,
                    None => {
                        return Some(json_error_opts(
                            StatusCode::NOT_FOUND,
                            "project_not_found",
                            "요청한 AF 프로젝트를 찾을 수 없어 reconcile을 실행하지 않았습니다.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
            } else {
                match resolve_af_project_cwd(ctx.data_dir, pid) {
                    Some(p) => p,
                    None if !pid.is_empty() && Path::new(pid).is_dir() => PathBuf::from(pid),
                    None => ctx.data_dir.to_path_buf(),
                }
            }
        } else {
            ctx.data_dir.to_path_buf()
        };
        let publish_cred = ctx_publish_credential(ctx);
        if op == "start" || op == "pm-start" {
            let start_host_mode = ctx.host_state.current_mode();
            let stop_check = run_db(ctx.db, move |db| {
                Ok(crate::policy_shadow::enforce_stop_policy(
                    db,
                    start_host_mode,
                    false,
                    false,
                ))
            })
            .await;
            if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
                return Some(stop_err.http_response(ctx.csp_host, ctx.skip_csp));
            }
        }
        let stage_settings = if op == "start" || op == "pm-start" {
            af_desk_db::read_settings_json(ctx.data_dir)
        } else {
            Value::Null
        };
        let stage_overrides = if op == "start" || op == "pm-start" {
            let flow_key_opt = non_empty_body_str(&body, &["composition", "flow"]);
            let known_steps = match flow_key_opt {
                Some(flow_key) => {
                    super::compositions::resolve_composition_step_ids(ctx.data_dir, &cwd, flow_key)
                        .await
                }
                None => None,
            };
            match parse_stage_model_overrides(
                &body,
                &stage_settings,
                known_steps.as_deref(),
                true,
                &resolve,
            ) {
                Ok(overrides) => overrides,
                Err((code, message)) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        code,
                        &message,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            }
        } else {
            BTreeMap::new()
        };
        let worker_model_before_step_models =
            crate::policy_shadow::extract_explicit_worker_model(&argv);
        let worker_effort_is_max =
            (op == "start" || op == "pm-start") && requested_effort_is_max(&body, &argv);
        let stage_effort_is_max = stage_overrides
            .values()
            .any(|entry| entry.effort.as_deref() == Some("max"));
        let effort_is_max = worker_effort_is_max || stage_effort_is_max;
        let mut started_host_id: Option<String> = None;
        if op == "start" || op == "pm-start" {
            let needs_probe = !stage_overrides.is_empty() || effort_is_max;
            if needs_probe {
                let launch = match resolve_af_launch_for_probe(
                    ctx.data_dir,
                    &cwd,
                    None,
                    publish_cred.is_some(),
                )
                .await
                {
                    Ok(pair) => pair,
                    Err(_) => {
                        let cap = if !stage_overrides.is_empty() {
                            crate::capability::Capability::AfStageModels
                        } else {
                            crate::capability::Capability::AfEffortMax
                        };
                        return Some(crate::capability::unavailable_response(
                            cap,
                            crate::capability::Reason::MissingDependency,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                };
                let caps = match ctx.server_state.as_deref() {
                    Some(state) => {
                        state
                            .af_cli_probe
                            .probe_or_cached_with_launch(
                                ctx.data_dir,
                                &cwd,
                                &launch.0,
                                launch.1.as_deref(),
                                publish_cred.is_some(),
                            )
                            .await
                    }
                    None => super::cli_capabilities::AfCliCapabilities::unavailable_all(
                        PathBuf::new(),
                        String::new(),
                        String::new(),
                        FeatureSupport::Unsupported,
                    ),
                };
                if caps.executable_path != launch.0 {
                    let cap = if !stage_overrides.is_empty() {
                        crate::capability::Capability::AfStageModels
                    } else {
                        crate::capability::Capability::AfEffortMax
                    };
                    return Some(crate::capability::unavailable_response(
                        cap,
                        crate::capability::Reason::MissingDependency,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if !stage_overrides.is_empty()
                    && (caps.stage_models != FeatureSupport::Supported
                        || caps.stage_model_syntax.is_none())
                {
                    let reason = match caps.stage_models {
                        FeatureSupport::Unsupported => crate::capability::Reason::Disabled,
                        _ => crate::capability::Reason::MissingDependency,
                    };
                    return Some(crate::capability::unavailable_response(
                        crate::capability::Capability::AfStageModels,
                        reason,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if effort_is_max
                    && (caps.effort_max != FeatureSupport::Supported
                        || caps.effort_max_syntax.is_none())
                {
                    let reason = match caps.effort_max {
                        FeatureSupport::Unsupported => crate::capability::Reason::Disabled,
                        _ => crate::capability::Reason::MissingDependency,
                    };
                    return Some(crate::capability::unavailable_response(
                        crate::capability::Capability::AfEffortMax,
                        reason,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let has_worker_model = requested_start_model(&body).is_some()
                    || argv
                        .iter()
                        .any(|a| a == "--model" || a.starts_with("--model="));
                if worker_effort_is_max && !has_worker_model {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "`--effort max` requires an explicit model.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                if let Some(syntax) = caps.stage_model_syntax
                    && !stage_overrides.is_empty()
                {
                    if stage_overrides
                        .values()
                        .any(|entry| entry.provider == SupportedProvider::Codex)
                    {
                        return Some(json_error_opts(
                            StatusCode::CONFLICT,
                            super::start_model::MANAGED_COST_UNOBSERVED,
                            "codex 관리 모드 워커는 비용을 관측하지 않아 단계별 모델 `af start`를 부르지 않았습니다.",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    argv = apply_stage_model_overrides(argv, &stage_overrides, syntax);
                }
                if let Some(syntax) = caps.effort_max_syntax
                    && effort_is_max
                {
                    argv = apply_effort_max_syntax(argv, syntax);
                }
            }
        }
        if op == "start" {
            let Some(host_id) = desk_host_id(ctx.data_dir, &cwd, publish_cred).await else {
                return Some(json_error_opts(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "host_id_unavailable",
                    "이 데스크톱의 호스트 id를 `af host id`로 얻지 못해 af start를 부르지 않았습니다.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            argv = with_host_arg(argv, &host_id);
            let project_arg = body.get("project").and_then(Value::as_str).unwrap_or("");
            let project_autonomy =
                resolve_project_autonomy_for_af_start(ctx.db, project_arg, &cwd).await;
            let preset = capped_worker_preset(
                ctx.data_dir,
                WorkerAutonomyPreset::from_project_autonomy(project_autonomy.as_deref()),
                TurnProvenance::for_actor(ctx.actor).attended,
            )
            .await;
            let provider = start_provider_from_argv(&argv);
            argv = with_exec_args(argv, preset.exec_args(provider));
            let pin = worker_pin_from_start_body(&body, &argv);
            let managed = argv.iter().any(|a| a == "--managed");
            argv = match apply_af_start_worker_pin(argv, pin.as_ref(), managed, is_class_b_off()) {
                Ok(v) => v,
                Err((code, message)) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        code,
                        &message,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            started_host_id = Some(host_id);
        }
        if op == "install" && !argv.iter().any(|a| a == "--root" || a == "--project") {
            argv.push("--root".to_string());
            argv.push(cwd.display().to_string());
            if body
                .get("removeV1Registrations")
                .or_else(|| body.get("remove_v1_registrations"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                argv.push("--remove-v1-registrations".to_string());
            }
        }
        let kind = if matches!(op, "board" | "doctor" | "cost") {
            AfCallKind::Read
        } else {
            AfCallKind::Write
        };
        let human = kind == AfCallKind::Write;
        let force_cleanup = body.get("forceCleanup").and_then(Value::as_bool);
        if op == "start" || op == "pm-start" {
            let start_host_mode = ctx.host_state.current_mode();
            let start_data_dir = ctx.data_dir.to_path_buf();
            let start_cwd = cwd.clone();
            let start_explicit_provider =
                crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                    .map(ToString::to_string);
            let requested_explicit_model = op
                .eq("start")
                .then(|| requested_start_model(&body))
                .flatten()
                .or(worker_model_before_step_models);
            let start_explicit_model = requested_explicit_model.clone();
            let stage_policy_targets: Vec<(String, String)> = stage_overrides
                .values()
                .map(|entry| (entry.provider.id().to_string(), entry.model.clone()))
                .collect();
            let policy_check = run_db(ctx.db, move |db| {
                let mut res = crate::policy_shadow::enforce_af_start_policy(
                    crate::policy_shadow::AfStartPolicyParams {
                        db,
                        data_dir: &start_data_dir,
                        host_mode: start_host_mode,
                        scope_paused: false,
                        project_paused: false,
                        explicit_provider: start_explicit_provider.as_deref(),
                        explicit_model: start_explicit_model.as_deref(),
                        write_target: Some(&start_cwd),
                    },
                )
                .map(|_| ());
                if res.is_ok() {
                    for (stage_provider, stage_model) in &stage_policy_targets {
                        res = crate::policy_shadow::enforce_af_start_policy(
                            crate::policy_shadow::AfStartPolicyParams {
                                db,
                                data_dir: &start_data_dir,
                                host_mode: start_host_mode,
                                scope_paused: false,
                                project_paused: false,
                                explicit_provider: Some(stage_provider.as_str()),
                                explicit_model: Some(stage_model.as_str()),
                                write_target: Some(&start_cwd),
                            },
                        )
                        .map(|_| ());
                        if res.is_err() {
                            break;
                        }
                    }
                }
                Ok(res)
            })
            .await;
            if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(policy_check) {
                return Some(stop_err.http_response(ctx.csp_host, ctx.skip_csp));
            }
            if op == "start"
                && let Some((code, message)) = codex_managed_start_refusal(&argv)
            {
                return Some(json_error_opts(
                    StatusCode::CONFLICT,
                    code,
                    &message,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let shadow_db = Arc::clone(ctx.db);
            let shadow_data_dir = ctx.data_dir.to_path_buf();
            let shadow_host_mode = ctx.host_state.current_mode();
            let shadow_cwd = cwd.clone();
            let shadow_explicit_provider =
                crate::policy_shadow::extract_explicit_flag_value(&argv, "--provider")
                    .map(ToString::to_string);
            let shadow_explicit_model = requested_explicit_model;
            let shadow_project = body
                .get("project")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            crate::policy_shadow::spawn_shadow_task("af_start_api", move || {
                let _ = crate::policy_shadow::evaluate_af_start_site_shadow(
                    crate::policy_shadow::AfStartShadowParams {
                        db: &shadow_db,
                        data_dir: &shadow_data_dir,
                        host_mode: shadow_host_mode,
                        site: "af_start_api",
                        ctx: crate::policy_shadow::ShadowContext {
                            bot_id: None,
                            project_id: shadow_project,
                            reference_id: Some("POST /api/af/start".to_string()),
                        },
                        scope_paused: false,
                        project_paused: false,
                        explicit_provider: shadow_explicit_provider.as_deref(),
                        explicit_model: shadow_explicit_model.as_deref(),
                        write_target: Some(&shadow_cwd),
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: shadow_explicit_provider.clone(),
                            model: shadow_explicit_model.clone(),
                            account: None,
                            autonomy: None,
                            ask: None,
                        },
                    },
                );
            });
        }
        let removal_id = if op == "project-remove"
            && let Some(target) = non_empty_body_str(&body, &["id", "project"]).map(str::to_owned)
        {
            match run_db(ctx.db, move |db| Registry::removal_id(db, target)).await {
                Ok(id) => id,
                Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
            }
        } else {
            None
        };
        let mut res = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &argv,
            kind,
            human,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: publish_cred,
        })
        .await;
        if op == "install"
            && let Ok(out) = &res
            && !out.timed_out
            && out.code == Some(0)
        {
            let root = crate::policy_shadow::extract_explicit_flag_value(&argv, "--root")
                .map(ToString::to_string)
                .unwrap_or_else(|| cwd.display().to_string());
            ctx.state
                .provider_update
                .record_af_install_success(ctx.data_dir, &root);
        }
        if op == "start"
            && let Ok(ref out) = res
            && !out.timed_out
            && out.code == Some(0)
            && let Some(state) = ctx.server_state.as_deref()
            && let Some(attach) = state.af_attach.as_deref()
        {
            attach.notify_start(Some(&cwd), started_host_id.as_deref());
        }
        if op == "project-remove"
            && let Ok(ref out) = res
            && should_reconcile_project_remove(out, force_cleanup)
        {
            let reconcile_argv = vec!["reconcile".to_string()];
            let _ = invoke_af_with_options(AfInvokeOptions {
                home_dir: ctx.data_dir,
                cwd: &cwd,
                argv: &reconcile_argv,
                kind,
                human,
                timeout_override: None,
                kill_grace_override: None,
                state_root_override: None,
                publish_credential: publish_cred,
            })
            .await;
            res = invoke_af_with_options(AfInvokeOptions {
                home_dir: ctx.data_dir,
                cwd: &cwd,
                argv: &argv,
                kind,
                human,
                timeout_override: None,
                kill_grace_override: None,
                state_root_override: None,
                publish_credential: publish_cred,
            })
            .await;
        }
        let mutated = kind == AfCallKind::Write
            && res
                .as_ref()
                .is_ok_and(|out| !out.timed_out && out.code == Some(0));
        let response = match (op, res) {
            ("project-add", result) => project_add_result_response(result, ctx).await,
            ("project-remove", Ok(out)) => {
                if mutated
                    && let Some(id) = removal_id
                    && let Err(err) = run_db(ctx.db, move |db| db.archive_project(&id)).await
                {
                    db_error_response(err, &ctx.as_batch1())
                } else {
                    project_remove_result_response(&out, ctx)
                }
            }
            ("start", Ok(out)) => af_start_result_response(&out, ctx),
            (_, result) => af_result_response(result, ctx),
        };
        if mutated
            && let Some(state) = &ctx.server_state
            && let Some(projector) = &state.af_projector
        {
            projector.notify_refresh();
        }
        return Some(response);
    }

    None
}

fn parse_safe_action_argv(val: Option<&Value>) -> Option<Vec<String>> {
    let items = val?.as_array()?;
    if items.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let s = item.as_str()?;
        if s.is_empty() || s.contains('\0') {
            return None;
        }
        out.push(s.to_string());
    }
    Some(out)
}

fn worktree_matches_run(candidate: &str, run_id: &str, run_json: &Value) -> bool {
    if candidate.is_empty() {
        return false;
    }
    let expected_int = format!("int-{run_id}");
    match run_json
        .get("worktree")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(wt) => candidate == wt || candidate == expected_int,
        None => candidate == expected_int,
    }
}

fn json_field_as_string(val: Option<&Value>) -> Option<String> {
    match val {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn is_valid_approve_argv(argv: &[String], run_id: &str, action: &Value, run_json: &Value) -> bool {
    if argv.first().map(String::as_str) != Some("continue") {
        return false;
    }
    let mut run_count = 0usize;
    let mut approve_token: Option<&str> = None;
    let mut approve_count = 0usize;
    let mut worktree_count = 0usize;
    let mut i = 1usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--run" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val != run_id {
                    return false;
                }
                run_count += 1;
                i += 2;
            }
            "--approve" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val.is_empty() {
                    return false;
                }
                approve_token = Some(val.as_str());
                approve_count += 1;
                i += 2;
            }
            "--worktree" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if !worktree_matches_run(val, run_id, run_json) {
                    return false;
                }
                worktree_count += 1;
                i += 2;
            }
            _ => return false,
        }
    }
    if run_count != 1 || approve_count != 1 || worktree_count > 1 {
        return false;
    }
    let Some(token) = approve_token else {
        return false;
    };
    if let Some(expected) = action
        .get("approval_id")
        .or_else(|| action.get("token"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        && token != expected
    {
        return false;
    }
    true
}

fn is_valid_spec_confirm_argv(
    argv: &[String],
    run_id: &str,
    action: &Value,
    run_json: &Value,
) -> bool {
    if argv.first().map(String::as_str) != Some("spec")
        || argv.get(1).map(String::as_str) != Some("confirm")
    {
        return false;
    }
    let mut worktree_count = 0usize;
    let mut run_count = 0usize;
    let mut rev_val: Option<&str> = None;
    let mut rev_count = 0usize;
    let mut delta_val: Option<&str> = None;
    let mut delta_count = 0usize;
    let mut i = 2usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--worktree" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if !worktree_matches_run(val, run_id, run_json) {
                    return false;
                }
                worktree_count += 1;
                i += 2;
            }
            "--run" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val != run_id {
                    return false;
                }
                run_count += 1;
                i += 2;
            }
            "--spec-rev" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                    return false;
                }
                rev_val = Some(val.as_str());
                rev_count += 1;
                i += 2;
            }
            "--delta" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val.is_empty() {
                    return false;
                }
                delta_val = Some(val.as_str());
                delta_count += 1;
                i += 2;
            }
            _ => return false,
        }
    }
    if worktree_count != 1 || run_count > 1 || rev_count != 1 || delta_count != 1 {
        return false;
    }
    if let Some(expected_rev) = json_field_as_string(action.get("spec_rev"))
        && rev_val != Some(expected_rev.as_str())
    {
        return false;
    }
    if let Some(expected_delta) = action
        .get("delta")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        && delta_val != Some(expected_delta)
    {
        return false;
    }
    true
}

fn is_valid_spec_approve_argv(
    argv: &[String],
    run_id: &str,
    action: &Value,
    run_json: &Value,
) -> bool {
    if argv.first().map(String::as_str) != Some("spec")
        || argv.get(1).map(String::as_str) != Some("approve")
    {
        return false;
    }
    let mut worktree_count = 0usize;
    let mut run_count = 0usize;
    let mut rev_val: Option<&str> = None;
    let mut rev_count = 0usize;
    let mut spec_id: Option<&str> = None;
    let mut i = 2usize;
    while i < argv.len() {
        match argv[i].as_str() {
            "--worktree" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if !worktree_matches_run(val, run_id, run_json) {
                    return false;
                }
                worktree_count += 1;
                i += 2;
            }
            "--run" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val != run_id {
                    return false;
                }
                run_count += 1;
                i += 2;
            }
            "--spec-rev" => {
                let Some(val) = argv.get(i + 1) else {
                    return false;
                };
                if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                    return false;
                }
                rev_val = Some(val.as_str());
                rev_count += 1;
                i += 2;
            }
            "--" => {
                if spec_id.is_some() || i + 2 != argv.len() || argv[i + 1].is_empty() {
                    return false;
                }
                spec_id = Some(argv[i + 1].as_str());
                i += 2;
            }
            raw if !raw.starts_with('-') => {
                if spec_id.is_some() || raw.is_empty() {
                    return false;
                }
                spec_id = Some(raw);
                i += 1;
            }
            _ => return false,
        }
    }
    if worktree_count != 1 || run_count > 1 || rev_count != 1 {
        return false;
    }
    let Some(id) = spec_id else {
        return false;
    };
    if let Some(expected_id) = action
        .get("spec_id")
        .or_else(|| action.get("spec"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        && id != expected_id
    {
        return false;
    }
    if let Some(expected_rev) = json_field_as_string(action.get("spec_rev"))
        && rev_val != Some(expected_rev.as_str())
    {
        return false;
    }
    true
}

fn extract_live_needs_you_run(
    snapshot: &Value,
    project_id: &str,
    run_id: &str,
    machine_state_root: Option<&str>,
) -> Option<Value> {
    let top_state_root = snapshot.get("state_root").and_then(Value::as_str);
    let projects = snapshot.get("projects").and_then(Value::as_array)?;
    let proj = projects.iter().find(|entry| {
        let board = entry
            .get("board")
            .filter(|v| v.is_object())
            .unwrap_or(entry);
        entry.get("id").and_then(Value::as_str) == Some(project_id)
            || board
                .get("project")
                .and_then(|p| p.get("id"))
                .and_then(Value::as_str)
                == Some(project_id)
    })?;
    let board = proj.get("board").filter(|v| v.is_object()).unwrap_or(proj);
    let proj_state_root = board
        .get("project")
        .and_then(|p| p.get("state_root"))
        .and_then(Value::as_str)
        .or(top_state_root);
    if af_desk_db::state_roots_differ(proj_state_root, machine_state_root) {
        return None;
    }
    let cards = board.get("cards").and_then(Value::as_array)?;
    let has_needs_you_card = cards.iter().any(|card| {
        card.get("run").and_then(Value::as_str) == Some(run_id)
            && card.get("card_state").and_then(Value::as_str) == Some("NEEDS_YOU")
    });
    if !has_needs_you_card {
        return None;
    }
    let runs = board.get("runs").and_then(Value::as_array)?;
    let run_val = runs.iter().find(|run| {
        run.get("run").and_then(Value::as_str) == Some(run_id)
            && run.get("card_state").and_then(Value::as_str) == Some("NEEDS_YOU")
    })?;
    Some(run_val.clone())
}

type ValidatedActCommand = (Vec<String>, Option<String>);
type ActRejection = (StatusCode, &'static str, &'static str);

fn resolve_validated_act_command(
    run_id: &str,
    op: &str,
    index: usize,
    action_key: &str,
    body: &Value,
    run_json: &Value,
) -> Result<ValidatedActCommand, ActRejection> {
    if run_json.get("card_state").and_then(Value::as_str) != Some("NEEDS_YOU") {
        return Err((
            StatusCode::CONFLICT,
            "action_unavailable",
            "Run is no longer waiting for human action.",
        ));
    }
    let Some(actions) = run_json.get("actions").and_then(Value::as_array) else {
        return Err((
            StatusCode::CONFLICT,
            "action_unavailable",
            "Latest board has no executable actions for this run.",
        ));
    };
    let matches: Vec<(usize, &Value)> = actions
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.get("op").and_then(Value::as_str) == Some(op)
                && super::attach_inbox::af_action_key(item).as_deref() == Some(action_key)
        })
        .collect();
    if matches.len() != 1 || matches[0].0 != index {
        return Err((
            StatusCode::CONFLICT,
            "action_unavailable",
            "Requested action is missing, stale, or ambiguous on the latest board.",
        ));
    }
    let action = matches[0].1;
    match op {
        "approve" => {
            let Some(argv) = parse_safe_action_argv(action.get("argv")) else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Approval action has invalid argv on the latest board.",
                ));
            };
            if !is_valid_approve_argv(&argv, run_id, action, run_json) {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Approval action argv does not match the allowed continue --approve contract.",
                ));
            }
            Ok((argv, None))
        }
        "spec_approve" => {
            let Some(argv) = parse_safe_action_argv(action.get("argv")) else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Spec action has invalid argv on the latest board.",
                ));
            };
            if !is_valid_spec_approve_argv(&argv, run_id, action, run_json) {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Spec action argv does not match the allowed spec approve contract.",
                ));
            }
            Ok((argv, None))
        }
        "spec_confirm" => {
            let Some(argv) = parse_safe_action_argv(action.get("argv")) else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Spec action has invalid argv on the latest board.",
                ));
            };
            if !is_valid_spec_confirm_argv(&argv, run_id, action, run_json) {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Spec action argv does not match the allowed spec confirm contract.",
                ));
            }
            Ok((argv, None))
        }
        "decide" => {
            let Some(decision_id) = action
                .get("decision")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Decision action is missing decision identifier.",
                ));
            };
            if action.get("input").and_then(Value::as_str) == Some("text") {
                let Some(text) = body
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                else {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Non-empty text answer is required for text decision actions.",
                    ));
                };
                let Some(argv) = parse_safe_action_argv(action.get("argv")) else {
                    return Err((
                        StatusCode::CONFLICT,
                        "action_unavailable",
                        "Text decision action has invalid argv on the latest board.",
                    ));
                };
                if !super::attach_inbox::is_valid_text_decision_argv(&argv)
                    || !worktree_matches_run(&argv[3], run_id, run_json)
                    || argv[5] != run_id
                    || argv[7] != decision_id
                {
                    return Err((
                        StatusCode::CONFLICT,
                        "action_unavailable",
                        "Text decision argv failed contract validation.",
                    ));
                }
                return Ok((argv, Some(text.to_string())));
            }
            let Some(choices) = action.get("choices").and_then(Value::as_array) else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Decision action has no choices on the latest board.",
                ));
            };
            let req_choice = body
                .get("choice")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let req_choice_key = body
                .get("choice_key")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            if req_choice.is_none() && req_choice_key.is_none() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Decision choice or choice_key is required.",
                ));
            }
            let matched_choices: Vec<&Value> = choices
                .iter()
                .filter(|choice| {
                    let key_ok = req_choice_key.is_none_or(|want| {
                        super::attach_inbox::af_action_choice_key(choice).as_deref() == Some(want)
                    });
                    let label_ok = req_choice.is_none_or(|want| {
                        choice.get("label").and_then(Value::as_str) == Some(want)
                    });
                    key_ok && label_ok
                })
                .collect();
            if matched_choices.len() != 1 {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Decision choice is missing, stale, or ambiguous on the latest board.",
                ));
            }
            let Some(argv) = parse_safe_action_argv(matched_choices[0].get("argv")) else {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Decision choice has invalid argv on the latest board.",
                ));
            };
            if !super::attach_inbox::is_valid_conditional_choice_argv(&argv)
                || !worktree_matches_run(&argv[3], run_id, run_json)
                || argv[5] != run_id
                || argv[10] != decision_id
            {
                return Err((
                    StatusCode::CONFLICT,
                    "action_unavailable",
                    "Decision choice argv is unavailable or missing --if-unanswered guard.",
                ));
            }
            Ok((argv, None))
        }
        _ => Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Unsupported board action op.",
        )),
    }
}

async fn handle_af_act(ctx: &Batch2Context<'_>, body: &Value) -> Response<Full<Bytes>> {
    if body.get("argv").is_some() {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Client-supplied argv is forbidden for /api/af/act.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Some(project) = non_empty_body_str(body, &["project"]) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Project is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(run_id) = non_empty_body_str(body, &["run"]) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Run is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(op) = non_empty_body_str(body, &["op"]) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Action op is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if !matches!(op, "approve" | "spec_approve" | "spec_confirm" | "decide") {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Action op must be approve, spec_approve, spec_confirm, or decide.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Some(index) = body
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
    else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Action index is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(action_key) = non_empty_body_str(body, &["action_key"]) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "action_key is required.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(cwd) = resolve_af_project_cwd(ctx.data_dir, project) else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Project is not registered in the latest board projection.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let reader = ProjectionReader::for_data_dir(ctx.data_dir);
    let Some(run_json) =
        reader.lookup_run_board_json(project, run_id, machine_state_root.as_deref())
    else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Run is not present on the latest board projection.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let (argv, stdin_text) =
        match resolve_validated_act_command(run_id, op, index, action_key, body, &run_json) {
            Ok(v) => v,
            Err((status, code, msg)) => {
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            }
        };
    let publish_cred = ctx_publish_credential(ctx);
    let board_argv = vec![
        "status".to_string(),
        "--all".to_string(),
        "--board".to_string(),
    ];
    let live_board = invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: &cwd,
        argv: &board_argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: publish_cred,
    })
    .await;
    let Ok(board_out) = live_board else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Live board revalidation failed before executing action.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    if board_out.timed_out || board_out.code != Some(0) {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Live board refresh failed before executing action.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let Ok(live_snapshot) = serde_json::from_str::<Value>(board_out.stdout.trim()) else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Live board snapshot was not valid JSON.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(live_run_json) = extract_live_needs_you_run(
        &live_snapshot,
        project,
        run_id,
        machine_state_root.as_deref(),
    ) else {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Run is no longer waiting for human action on the live board.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let (live_argv, live_stdin) =
        match resolve_validated_act_command(run_id, op, index, action_key, body, &live_run_json) {
            Ok(v) => v,
            Err((status, code, msg)) => {
                return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
            }
        };
    if live_argv != argv || live_stdin != stdin_text {
        return json_error_opts(
            StatusCode::CONFLICT,
            "action_unavailable",
            "Action changed on the live board before execution.",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let res = invoke_af_with_options_and_stdin(
        AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &live_argv,
            kind: AfCallKind::Write,
            human: true,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: publish_cred,
        },
        live_stdin.as_deref().map(str::as_bytes),
    )
    .await;
    let mutated = res
        .as_ref()
        .is_ok_and(|out| !out.timed_out && out.code == Some(0));
    let response = af_result_response(res, ctx);
    if mutated
        && let Some(state) = &ctx.server_state
        && let Some(projector) = &state.af_projector
    {
        projector.notify_refresh();
    }
    response
}

fn should_reconcile_project_remove(out: &AfInvokeResult, force_cleanup: Option<bool>) -> bool {
    if out.timed_out || out.code.is_none_or(|c| c == 0) {
        return false;
    }
    match force_cleanup {
        Some(true) => {
            classify_project_remove_error(out).is_some_and(|(code, _, _)| code != "eacces_path")
        }
        Some(false) => false,
        None => is_project_remove_pending_cleanup_busy(out),
    }
}

fn is_project_remove_pending_cleanup_busy(out: &AfInvokeResult) -> bool {
    if out.timed_out || out.code.is_none_or(|c| c == 0) {
        return false;
    }
    let lower = format!("{}\n{}", out.stderr, out.stdout).to_ascii_lowercase();
    lower.contains("project_busy")
        && lower.contains("pending cleanup")
        && !lower.contains("unfinished run")
}

fn extract_eacces_path(text: &str) -> Option<String> {
    if let Ok(val) = serde_json::from_str::<Value>(text.trim())
        && let Some(p) = val
            .get("path")
            .or_else(|| val.get("targetPath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(p.to_string());
    }
    for quote in ['\'', '"'] {
        let mut rest = text;
        while let Some(start) = rest.find(quote) {
            let after = &rest[start + 1..];
            if let Some(end) = after.find(quote) {
                let candidate = after[..end].trim();
                if candidate.starts_with('/') || candidate.contains(":\\") {
                    return Some(candidate.to_string());
                }
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
    }
    for token in text.split_whitespace() {
        let trimmed =
            token.trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '(' | ')' | '\'' | '"'));
        if trimmed.starts_with('/') && trimmed.len() > 1 {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn classify_project_remove_error(
    out: &AfInvokeResult,
) -> Option<(&'static str, String, Option<String>)> {
    if !out.timed_out && out.code == Some(0) {
        return None;
    }
    let combined = format!("{}\n{}", out.stderr, out.stdout);
    let parsed_json = serde_json::from_str::<Value>(out.stderr.trim())
        .or_else(|_| serde_json::from_str::<Value>(out.stdout.trim()))
        .ok();
    let message = parsed_json
        .as_ref()
        .and_then(|v| {
            v.get("message")
                .or_else(|| v.get("error").and_then(|e| e.get("message")))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let err = out.stderr.trim();
            if !err.is_empty() {
                err.to_string()
            } else {
                let st = out.stdout.trim();
                if !st.is_empty() {
                    st.to_string()
                } else {
                    "Project removal failed".to_string()
                }
            }
        });
    let lower = combined.to_ascii_lowercase();
    if lower.contains("eacces")
        || lower.contains("eperm")
        || lower.contains("permission denied")
        || lower.contains("operation not permitted")
    {
        let path = parsed_json
            .as_ref()
            .and_then(|v| {
                v.get("path")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .or_else(|| extract_eacces_path(&combined));
        return Some(("eacces_path", message, path));
    }
    if lower.contains("unfinished run")
        || lower.contains("active run")
        || lower.contains("active_runs")
        || lower.contains("unfinished_runs")
    {
        return Some(("active_runs", message, None));
    }
    if lower.contains("pending cleanup")
        || lower.contains("pending_cleanup")
        || lower.contains("project_busy")
    {
        return Some(("pending_cleanup", message, None));
    }
    Some(("pending_cleanup", message, None))
}

fn project_remove_result_response(
    out: &AfInvokeResult,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let status = if out.timed_out {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        StatusCode::OK
    };
    let mut payload = json!({
        "code": out.code,
        "stdout": out.stdout,
        "stderr": out.stderr,
        "timedOut": out.timed_out,
    });
    if let Some((error_code, message, path)) = classify_project_remove_error(out)
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "errorCode".to_string(),
            Value::String(error_code.to_string()),
        );
        obj.insert("message".to_string(), Value::String(message));
        if let Some(p) = path {
            obj.insert("path".to_string(), Value::String(p));
        }
    }
    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}

fn resolve_reconcile_cwd(data_dir: &Path, argv: &mut [String]) -> Option<PathBuf> {
    let [_, flag, selector, ..] = argv else {
        return None;
    };
    if flag != "--project" {
        return None;
    }
    let path = Path::new(selector);
    if !path.is_absolute() {
        return resolve_af_project_cwd(data_dir, selector);
    }
    let canonical = fs::canonicalize(path).ok()?;
    let root = crate::workspace_isolation::canonical_workspace_lease_key(&canonical);
    let conn = ProjectionReader::for_data_dir(data_dir).open_readonly()?;
    let mut statement = conn.prepare("SELECT id, path FROM projects").ok()?;
    let mut rows = statement.query([]).ok()?;
    let mut matched = None;
    while let Some(row) = rows.next().ok()? {
        let registered = PathBuf::from(row.get::<_, String>(1).ok()?);
        if !registered.is_absolute() || fs::canonicalize(registered).ok().as_ref() != Some(&root) {
            continue;
        }
        if matched.is_some() || !root.is_dir() {
            return None;
        }
        matched = Some(row.get::<_, String>(0).ok()?);
    }
    *selector = matched?;
    Some(root)
}

fn validate_reconcile_run_id(raw: &str) -> Result<String, (&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(("invalid_request", format!("Invalid reconcile run: {raw}")));
    }
    Ok(trimmed.to_string())
}

fn validate_reconcile_project_id(raw: &str) -> Result<String, (&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.contains('\0') {
        return Err((
            "invalid_request",
            "Project must be a non-empty identifier when specified.".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

type ScreenAfOpTarget = (Vec<String>, bool);
type ScreenAfOpError = (&'static str, String);

fn optional_project_target(body: &Value) -> Result<Option<String>, ScreenAfOpError> {
    match body.get("project") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(project)) => validate_reconcile_project_id(project).map(Some),
        Some(_) => Err((
            "invalid_request",
            "Project must be a string when specified.".to_string(),
        )),
    }
}

fn build_reconcile_argv(body: &Value) -> Result<Option<ScreenAfOpTarget>, ScreenAfOpError> {
    let mut target_project = optional_project_target(body)?;
    let mut target_run: Option<String> = match body.get("run") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(validate_reconcile_run_id(s)?),
        Some(_) => {
            return Err((
                "invalid_request",
                "Run must be a string when specified.".to_string(),
            ));
        }
    };
    let mut has_all = match body.get("all") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(all)) => *all,
        Some(_) => {
            return Err((
                "invalid_request",
                "All must be a boolean when specified.".to_string(),
            ));
        }
    };
    let mut timeout: Option<String> = None;
    let mut end_workers = false;
    let mut rearm = false;

    if let Some(raw_argv) = body.get("argv")
        && !raw_argv.is_null()
    {
        let Some(items) = raw_argv.as_array() else {
            return Err((
                "invalid_request",
                "argv must be an array of strings.".to_string(),
            ));
        };
        let mut idx = 0;
        while idx < items.len() {
            let Some(token) = items[idx].as_str() else {
                return Err(("invalid_request", "argv items must be strings.".to_string()));
            };
            if token == "--all" {
                if has_all {
                    return Err((
                        "invalid_request",
                        "Duplicate --all flag in reconcile request.".to_string(),
                    ));
                }
                has_all = true;
                idx += 1;
            } else if token == "--project" {
                let Some(val) = items.get(idx + 1).and_then(Value::as_str) else {
                    return Err((
                        "invalid_request",
                        "Missing value for --project in reconcile request.".to_string(),
                    ));
                };
                if target_project.is_some() {
                    return Err((
                        "invalid_request",
                        "Duplicate or conflicting --project target in reconcile request."
                            .to_string(),
                    ));
                }
                target_project = Some(validate_reconcile_project_id(val)?);
                idx += 2;
            } else if let Some(val) = token.strip_prefix("--project=") {
                if target_project.is_some() {
                    return Err((
                        "invalid_request",
                        "Duplicate or conflicting --project target in reconcile request."
                            .to_string(),
                    ));
                }
                target_project = Some(validate_reconcile_project_id(val)?);
                idx += 1;
            } else if token == "--run" {
                let Some(val) = items.get(idx + 1).and_then(Value::as_str) else {
                    return Err((
                        "invalid_request",
                        "Missing value for --run in reconcile request.".to_string(),
                    ));
                };
                if target_run.is_some() {
                    return Err((
                        "invalid_request",
                        "Duplicate or conflicting --run target in reconcile request.".to_string(),
                    ));
                }
                target_run = Some(validate_reconcile_run_id(val)?);
                idx += 2;
            } else if let Some(val) = token.strip_prefix("--run=") {
                if target_run.is_some() {
                    return Err((
                        "invalid_request",
                        "Duplicate or conflicting --run target in reconcile request.".to_string(),
                    ));
                }
                target_run = Some(validate_reconcile_run_id(val)?);
                idx += 1;
            } else if token == "--timeout" {
                let Some(val) = items.get(idx + 1).and_then(Value::as_str) else {
                    return Err((
                        "invalid_request",
                        "Missing value for --timeout in reconcile request.".to_string(),
                    ));
                };
                if timeout.is_some() || val.is_empty() || !val.chars().all(|c| c.is_ascii_digit()) {
                    return Err((
                        "invalid_request",
                        "Invalid or duplicate --timeout in reconcile request.".to_string(),
                    ));
                }
                timeout = Some(val.to_string());
                idx += 2;
            } else if let Some(val) = token.strip_prefix("--timeout=") {
                if timeout.is_some() || val.is_empty() || !val.chars().all(|c| c.is_ascii_digit()) {
                    return Err((
                        "invalid_request",
                        "Invalid or duplicate --timeout in reconcile request.".to_string(),
                    ));
                }
                timeout = Some(val.to_string());
                idx += 1;
            } else if token == "--end-workers" {
                if end_workers {
                    return Err((
                        "invalid_request",
                        "Duplicate --end-workers flag in reconcile request.".to_string(),
                    ));
                }
                end_workers = true;
                idx += 1;
            } else if token == "--rearm" {
                if rearm {
                    return Err((
                        "invalid_request",
                        "Duplicate --rearm flag in reconcile request.".to_string(),
                    ));
                }
                rearm = true;
                idx += 1;
            } else {
                return Err((
                    "invalid_request",
                    format!("Unsupported reconcile argument: {token}"),
                ));
            }
        }
    }

    if has_all && target_run.is_some() {
        return Err((
            "invalid_request",
            "reconcile cannot combine --run and --all.".to_string(),
        ));
    }

    let mut out = vec!["reconcile".to_string()];
    let needs_project = target_project.is_some();
    if let Some(pid) = target_project {
        out.push("--project".to_string());
        out.push(pid);
    }
    if has_all {
        out.push("--all".to_string());
    } else if let Some(run) = target_run {
        out.push("--run".to_string());
        out.push(run);
    }
    if let Some(secs) = timeout {
        out.push("--timeout".to_string());
        out.push(secs);
    }
    if end_workers {
        out.push("--end-workers".to_string());
    }
    if rearm {
        out.push("--rearm".to_string());
    }
    Ok(Some((out, needs_project)))
}

pub(crate) fn non_empty_body_str<'a>(body: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = body
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

fn hold_mode_flag(body: &Value) -> Option<&'static str> {
    match body.get("mode").and_then(Value::as_str) {
        Some("pause") => Some("--pause"),
        Some("cancel") => Some("--cancel"),
        Some("clear") => Some("--clear"),
        _ => None,
    }
}

pub(crate) fn parse_project_add_registration(stdout: &str) -> Option<Value> {
    let val = serde_json::from_str::<Value>(stdout.trim()).ok()?;
    let proj = val.get("project")?;
    let id = proj.get("id").and_then(Value::as_str)?.trim();
    let path = proj.get("path").and_then(Value::as_str)?.trim();
    if id.is_empty() || path.is_empty() {
        return None;
    }
    Some(val)
}

type AfOpArgvError = (&'static str, String);

fn pinned_body_str<'a>(
    body: &'a Value,
    key: &str,
    valid: fn(&str) -> bool,
) -> Result<Option<&'a str>, AfOpArgvError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) if raw.trim().is_empty() => Ok(None),
        Some(Value::String(raw)) if valid(raw) => Ok(Some(raw)),
        Some(_) => Err(("invalid_request", format!("Invalid {key}"))),
    }
}

pub(crate) fn is_canonical_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

pub(super) fn is_uuidv7(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

fn is_origin_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn pinned_request_id(body: &Value) -> Result<Option<String>, AfOpArgvError> {
    let snake =
        pinned_body_str(body, "request_id", is_canonical_uuid)?.map(str::to_ascii_lowercase);
    let camel = pinned_body_str(body, "requestId", is_canonical_uuid)?.map(str::to_ascii_lowercase);
    match (snake, camel) {
        (Some(a), Some(b)) if a != b => Err((
            "abort_target_ambiguous",
            "request_id and requestId differ".to_string(),
        )),
        (a, b) => Ok(a.or(b)),
    }
}

fn pinned_target_argv(op: &str, body: &Value) -> AfOpArgvResult {
    if non_empty_body_str(body, &["project"]).is_none() {
        return Err(("invalid_request", "Project is required".to_string()));
    }
    let run = pinned_body_str(body, "run", is_uuidv7)?;
    let card = pinned_body_str(body, "card", is_origin_id)?;
    let argv: Vec<String> = match op {
        "abort" => {
            let request = pinned_request_id(body)?;
            let target = match (request, card, run) {
                (Some(id), None, None) => ["--request".to_string(), id],
                (None, Some(card), None) => ["--origin".to_string(), format!("card:{card}")],
                (None, None, _) => {
                    return Err((
                        "abort_target_required",
                        "Abort requires request_id or card; use abort-run for a run".to_string(),
                    ));
                }
                _ => {
                    return Err((
                        "abort_target_ambiguous",
                        "Abort accepts only one of request_id, card or run".to_string(),
                    ));
                }
            };
            let mut out = vec!["abort".to_string()];
            out.extend(target);
            out
        }
        "abort-run" => {
            let Some(run) = run else {
                return Err((
                    "abort_target_required",
                    "Abort-run requires run".to_string(),
                ));
            };
            vec!["abort".to_string(), "--run".to_string(), run.to_string()]
        }
        "claim" => {
            let Some(card) = card else {
                return Err(("invalid_request", "Card is required".to_string()));
            };
            vec![
                "host".to_string(),
                "claim".to_string(),
                "--origin".to_string(),
                format!("card:{card}"),
            ]
        }
        "close" => {
            let Some(run) = run else {
                return Err(("invalid_request", "Run is required".to_string()));
            };
            vec![
                "reconcile".to_string(),
                "--run".to_string(),
                run.to_string(),
                "--end-workers".to_string(),
            ]
        }
        _ => return Ok(None),
    };
    Ok(Some((argv, true)))
}

pub(crate) type AfOpArgvResult = Result<Option<(Vec<String>, bool)>, (&'static str, String)>;

enum StartModelMode {
    Passthrough,
    Screen(Option<StartModelArgs>),
}

pub(crate) fn build_af_op_argv(op: &str, body: &Value) -> AfOpArgvResult {
    build_af_op_argv_with_mode(op, body, StartModelMode::Passthrough)
}

pub fn build_screen_af_op_argv(
    op: &str,
    body: &Value,
    resolve: &dyn Fn(SupportedProvider, &str) -> Option<String>,
) -> AfOpArgvResult {
    let mode = if op == "start" {
        StartModelMode::Screen(select_start_model(body, resolve)?)
    } else {
        StartModelMode::Passthrough
    };
    build_af_op_argv_with_mode(op, body, mode)
}

fn build_af_op_argv_with_mode(
    op: &str,
    body: &Value,
    start_model: StartModelMode,
) -> AfOpArgvResult {
    let mut needs_project = true;
    let mut args = match op {
        "hold-global" => {
            needs_project = false;
            let mut out = vec!["hold".to_string(), "--global".to_string()];
            if let Some(flag) = hold_mode_flag(body) {
                out.push(flag.to_string());
            }
            out
        }
        "project-add" => {
            let Some(path) = non_empty_body_str(body, &["path"]) else {
                return Err(("invalid_request", "Project path is required".to_string()));
            };
            needs_project = false;
            vec!["project".to_string(), "add".to_string(), path.to_string()]
        }
        "project-remove" => {
            let Some(id) = non_empty_body_str(body, &["id", "project"]) else {
                return Err(("invalid_request", "Project id is required".to_string()));
            };
            needs_project = false;
            vec!["project".to_string(), "remove".to_string(), id.to_string()]
        }
        "install" => {
            if let Some(path) = non_empty_body_str(body, &["path"]) {
                needs_project = false;
                vec![
                    "install".to_string(),
                    "--root".to_string(),
                    path.to_string(),
                    "--remove-v1-registrations".to_string(),
                ]
            } else if let Some(project) = non_empty_body_str(body, &["project"]) {
                let mut out = vec![
                    "install".to_string(),
                    "--project".to_string(),
                    project.to_string(),
                ];
                if body
                    .get("removeV1Registrations")
                    .or_else(|| body.get("remove_v1_registrations"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    out.push("--remove-v1-registrations".to_string());
                }
                out
            } else {
                vec!["install".to_string()]
            }
        }
        "board" => vec!["status".to_string(), "--board".to_string()],
        "reconcile" => return build_reconcile_argv(body),
        "doctor" => {
            needs_project = false;
            let mut out = vec![op.to_string()];
            if body
                .get("argv")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
                && let Some(project) = optional_project_target(body)?
            {
                out.push("--project".to_string());
                out.push(project);
            }
            out
        }
        "hold" => {
            let mut out = vec!["hold".to_string()];
            if body.get("global").and_then(Value::as_bool) == Some(true) {
                out.push("--global".to_string());
                needs_project = false;
            }
            if let Some(flag) = hold_mode_flag(body) {
                out.push(flag.to_string());
            }
            out
        }
        "start" | "pm-start" => {
            let mut out = vec![if op == "pm-start" {
                "pm-start".to_string()
            } else {
                "start".to_string()
            }];
            let request_id = non_empty_body_str(body, &["request_id", "requestId"])
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let origin = non_empty_body_str(body, &["origin"])
                .map(ToString::to_string)
                .or_else(|| non_empty_body_str(body, &["card"]).map(|c| format!("card:{c}")))
                .unwrap_or_else(|| format!("desk:{request_id}"));
            out.push("--request-id".to_string());
            out.push(request_id);
            out.push("--origin".to_string());
            out.push(origin);
            if let Some(title) = non_empty_body_str(body, &["title"]) {
                out.push("--title".to_string());
                out.push(title.to_string());
            }
            if let Some(provider) = non_empty_body_str(body, &["provider"]) {
                let official = SupportedProvider::from_id(provider)
                    .map_err(|err| ("invalid_provider", err.to_string()))?;
                if !official.descriptor().capabilities.af_coding_delegation {
                    return Err((
                        "unsupported_af_coding_provider",
                        format!(
                            "프로바이더 '{}'는 `af start --provider` 코딩 위임을 지원하지 않습니다.",
                            official.id()
                        ),
                    ));
                }
                out.push("--provider".to_string());
                out.push(official.id().to_string());
            }
            if let Some(comp) = non_empty_body_str(body, &["composition"]) {
                out.push("--composition".to_string());
                out.push(comp.to_string());
            }
            if let Some(route) = non_empty_body_str(body, &["route"]) {
                out.push("--route".to_string());
                out.push(route.to_string());
            }
            if let Some(flow) = non_empty_body_str(body, &["flow"]) {
                out.push("--flow".to_string());
                out.push(flow.to_string());
            }
            if let Some(reason) = non_empty_body_str(body, &["reason"]) {
                out.push("--reason".to_string());
                out.push(reason.to_string());
            }
            if let Some(spec) = non_empty_body_str(body, &["spec"]) {
                out.push("--spec".to_string());
                out.push(spec.to_string());
            }
            if let Some(profile) = non_empty_body_str(body, &["profile"]) {
                out.push("--profile".to_string());
                out.push(profile.to_string());
            }
            match &start_model {
                StartModelMode::Screen(selected) => {
                    if let Some(args) = selected {
                        out.push("--model".to_string());
                        out.push(args.worker_model.clone());
                    }
                }
                StartModelMode::Passthrough => {
                    if let Some(model) = non_empty_body_str(body, &["model"])
                        && !model.eq_ignore_ascii_case("default")
                    {
                        let spec = if model.contains('=') {
                            model.to_string()
                        } else {
                            format!("worker={model}")
                        };
                        out.push("--model".to_string());
                        out.push(spec);
                    }
                }
            }
            if let Some(effort) = non_empty_body_str(body, &["effort"]) {
                let normalized = normalize_worker_effort_value(effort)?;
                out.push("--effort".to_string());
                out.push(format!("worker={normalized}"));
            }
            if body.get("managed").and_then(Value::as_bool) == Some(true)
                || matches!(start_model, StartModelMode::Screen(Some(_)))
            {
                out.push("--managed".to_string());
            }
            if body.get("allowDirty").and_then(Value::as_bool) == Some(true) {
                out.push("--allow-dirty".to_string());
            }
            if body.get("reuseExistingWorktree").and_then(Value::as_bool) == Some(true) {
                out.push("--reuse-existing-worktree".to_string());
            }
            if body.get("noApproval").and_then(Value::as_bool) == Some(true) {
                out.push("--no-approval".to_string());
            }
            if let Some(extra) = body.get("argv").and_then(Value::as_array) {
                let mut seen_effort = out.iter().any(|a| a == "--effort");
                let mut expect_effort_val = false;
                for item in extra {
                    if let Some(s) = item.as_str() {
                        if expect_effort_val {
                            let _ = normalize_worker_effort_value(s)?;
                            expect_effort_val = false;
                            out.push(s.to_string());
                            continue;
                        }
                        if s == "--host" || s.starts_with("--host=") {
                            return Err((
                                "invalid_request",
                                "`--host`는 Desk만 정합니다. 요청의 argv에 넣을 수 없습니다."
                                    .to_string(),
                            ));
                        }
                        if s == "--exec-arg" || s.starts_with("--exec-arg=") {
                            return Err((
                                "invalid_request",
                                "`--exec-arg`는 호스트 프리셋만 정합니다. 요청의 argv에 넣을 수 없습니다."
                                    .to_string(),
                            ));
                        }
                        if s == "--effort" {
                            if seen_effort {
                                return Err((
                                    "invalid_request",
                                    "`--effort` 인자를 중복 지정할 수 없습니다.".to_string(),
                                ));
                            }
                            seen_effort = true;
                            expect_effort_val = true;
                        } else if let Some(val) = s.strip_prefix("--effort=") {
                            if seen_effort {
                                return Err((
                                    "invalid_request",
                                    "`--effort` 인자를 중복 지정할 수 없습니다.".to_string(),
                                ));
                            }
                            let _ = normalize_worker_effort_value(val)?;
                            seen_effort = true;
                        }
                        out.push(s.to_string());
                    }
                }
                if expect_effort_val {
                    return Err((
                        "invalid_request",
                        "`--effort`에는 값이 필요합니다.".to_string(),
                    ));
                }
            }
            if let Some(task) = non_empty_body_str(body, &["task", "prompt"]) {
                let task = super::start_task::deliverable_task(task);
                require_task_text(&task)?;
                out.push(task.into_owned());
            }
            return Ok(Some((out, needs_project)));
        }
        "abort" | "abort-run" | "claim" | "close" => return pinned_target_argv(op, body),
        "cost" => {
            if non_empty_body_str(body, &["project"]).is_none() {
                return Err(("invalid_request", "Project is required".to_string()));
            }
            let Some(run) = body.get("run").and_then(Value::as_str) else {
                return Err(("invalid_request", "Run is required".to_string()));
            };
            if run.is_empty()
                || run.starts_with('-')
                || run.contains("..")
                || run.contains('/')
                || run.contains('\\')
                || run.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(("invalid_request", format!("Invalid run: {run}")));
            }
            return Ok(Some((
                vec![
                    "cost".to_string(),
                    "--run".to_string(),
                    run.to_string(),
                    "--by".to_string(),
                    "task".to_string(),
                ],
                true,
            )));
        }
        "publish" | "pause" | "resume" | "unhold" | "approve" | "decide" | "merge" | "retro" => {
            vec![op.to_string()]
        }
        _ => return Ok(None),
    };
    if let Some(run) = body.get("run").and_then(Value::as_str) {
        args.push("--run".to_string());
        args.push(run.to_string());
    }
    if let Some(card) = body.get("card").and_then(Value::as_str) {
        args.push("--card".to_string());
        args.push(card.to_string());
    }
    if let Some(reason) = body.get("reason").and_then(Value::as_str) {
        args.push("--reason".to_string());
        args.push(reason.to_string());
    }
    if let Some(decision) = body.get("decision").and_then(Value::as_str) {
        args.push("--decision".to_string());
        args.push(decision.to_string());
    }
    if let Some(extra) = body.get("argv").and_then(Value::as_array) {
        for item in extra {
            if let Some(s) = item.as_str() {
                args.push(s.to_string());
            }
        }
    }
    if op == "merge"
        && let Some(sha) = confirmed_merge_commit(body)?
    {
        args.push("--expect".to_string());
        args.push(sha.to_string());
    }
    Ok(Some((args, needs_project)))
}

fn confirmed_merge_commit(body: &Value) -> Result<Option<&str>, ScreenAfOpError> {
    use crate::factory::af_port::is_valid_commit_sha;

    let extra: Vec<&str> = body
        .get("argv")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let named: Vec<usize> = extra
        .iter()
        .enumerate()
        .filter(|(_, arg)| **arg == "--expect" || arg.starts_with("--expect="))
        .map(|(index, _)| index)
        .collect();
    let conflicts = extra.iter().any(|arg| matches!(*arg, "--observed" | "--"));
    let refusal = (
        "invalid_request",
        "merge needs the full commit SHA confirmed on screen in expect.".to_string(),
    );
    match (body.get("expect"), named.as_slice()) {
        (Some(expect), []) if !conflicts => expect
            .as_str()
            .map(str::trim)
            .filter(|sha| is_valid_commit_sha(sha))
            .map(Some)
            .ok_or(refusal),
        (None, [index]) if !conflicts && extra[*index] == "--expect" => extra
            .get(index + 1)
            .filter(|sha| sha.trim() == **sha && is_valid_commit_sha(sha))
            .map(|_| None)
            .ok_or(refusal),
        (None, []) => match extra.as_slice() {
            ["--observed"] => Ok(None),
            ["--run", run, "--observed"] | ["--observed", "--run", run]
                if !run.starts_with('-') =>
            {
                Ok(None)
            }
            _ => Err(refusal),
        },
        _ => Err(refusal),
    }
}

fn require_task_text(task: &str) -> Result<(), ScreenAfOpError> {
    if task.starts_with('-') {
        return Err((
            "invalid_request",
            "af start would read this task as an option. Start the task with a word.".to_string(),
        ));
    }
    Ok(())
}

fn resolve_af_verb(argv: &[String]) -> Option<&str> {
    let mut i = 0usize;
    while i < argv.len() {
        let tok = argv[i].as_str();
        if tok.is_empty() || tok == "--" {
            return None;
        }
        if tok == "--project" {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(tok);
    }
    None
}

/// Returns `true` only for write-kind `af publish` invocations eligible for scoped Git credential injection.
pub fn is_publish_af_call(kind: AfCallKind, argv: &[String]) -> bool {
    kind == AfCallKind::Write && resolve_af_verb(argv) == Some("publish")
}

pub fn default_af_timeout(kind: AfCallKind, argv: &[String]) -> Duration {
    if kind == AfCallKind::Read {
        return AF_READ_TIMEOUT;
    }
    let verb = resolve_af_verb(argv);
    if matches!(verb, Some("start") | Some("hold-global")) {
        return AF_LONG_WRITE_TIMEOUT;
    }
    let dash_idx = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
    let flag_args = &argv[..dash_idx];
    if verb == Some("hold") && flag_args.iter().any(|a| a == "--global") {
        return AF_LONG_WRITE_TIMEOUT;
    }
    AF_WRITE_TIMEOUT
}

fn verify_locked_executable(path: &Path) -> Result<(), AfInvokeError> {
    if !path.is_absolute() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must be absolute: {}", path.display()),
        });
    }
    let lstat = fs::symlink_metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable missing: {}", path.display()),
    })?;
    if lstat.file_type().is_symlink() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must not be a symlink: {}", path.display()),
        });
    }
    if let Some(parent) = path.parent()
        && parent.file_name().and_then(|s| s.to_str()) == Some("current")
        && let Ok(pmeta) = fs::symlink_metadata(parent)
        && pmeta.file_type().is_symlink()
    {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "Locked af parent 'current' must not be a symlink: {}",
                parent.display()
            ),
        });
    }
    let meta = fs::metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable not accessible: {}", path.display()),
    })?;
    if !meta.is_file() {
        return Err(AfInvokeError {
            code: "af_not_executable",
            message: format!("Locked af path is not a regular file: {}", path.display()),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(AfInvokeError {
                code: "af_not_executable",
                message: format!("Locked af path is not executable: {}", path.display()),
            });
        }
    }
    Ok(())
}

fn read_tools_lock_af_path(lock_file: &Path) -> Result<PathBuf, AfInvokeError> {
    let raw = fs::read_to_string(lock_file).map_err(|err| AfInvokeError {
        code: if err.kind() == std::io::ErrorKind::NotFound {
            "tools_lock_missing"
        } else {
            "tools_lock_invalid"
        },
        message: format!("Failed to read {}: {err}", lock_file.display()),
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|err| AfInvokeError {
        code: "tools_lock_invalid",
        message: format!("Invalid JSON in {}: {err}", lock_file.display()),
    })?;
    if val.get("schema").and_then(Value::as_i64) != Some(1) {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "tools.lock.json schema must equal 1 in {}",
                lock_file.display()
            ),
        });
    }
    let af_path_str = val
        .get("af")
        .and_then(|a| a.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Missing af.path in {}", lock_file.display()),
        })?;
    let af_path = PathBuf::from(af_path_str);
    verify_locked_executable(&af_path)?;
    Ok(af_path)
}

fn read_tools_lock_provider_path(
    lock_file: &Path,
    provider: SupportedProvider,
) -> Result<PathBuf, AfInvokeError> {
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err(AfInvokeError {
            code: "unsupported_af_coding_provider",
            message: format!("Provider '{}' is not an af coding worker", provider.id()),
        });
    }
    let raw = fs::read_to_string(lock_file).map_err(|err| AfInvokeError {
        code: if err.kind() == std::io::ErrorKind::NotFound {
            "tools_lock_missing"
        } else {
            "tools_lock_invalid"
        },
        message: format!("Failed to read {}: {err}", lock_file.display()),
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|err| AfInvokeError {
        code: "tools_lock_invalid",
        message: format!("Invalid JSON in {}: {err}", lock_file.display()),
    })?;
    if val.get("schema").and_then(Value::as_i64) != Some(1) {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "tools.lock.json schema must equal 1 in {}",
                lock_file.display()
            ),
        });
    }
    let provider_path_str = val
        .get("providers")
        .and_then(|p| p.get(provider.id()))
        .and_then(|entry| entry.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AfInvokeError {
            code: "tools_lock_provider_missing",
            message: format!(
                "Missing providers.{}.path in {}",
                provider.id(),
                lock_file.display()
            ),
        })?;
    let provider_path = PathBuf::from(provider_path_str);
    verify_locked_executable(&provider_path)?;
    Ok(provider_path)
}

fn resolve_locked_provider_from_roots(
    home_dir: &Path,
    state_root: Option<&Path>,
    xdg_fallback_root: Option<&Path>,
    provider: SupportedProvider,
) -> Result<PathBuf, AfInvokeError> {
    if let Some(root) = state_root {
        let root_lock = root.join("tools.lock.json");
        if fs::symlink_metadata(&root_lock).is_ok() {
            return read_tools_lock_provider_path(&root_lock, provider);
        }
    }
    let home_lock = home_dir.join("tools.lock.json");
    if fs::symlink_metadata(&home_lock).is_ok() {
        return read_tools_lock_provider_path(&home_lock, provider);
    }
    if let Some(root) = xdg_fallback_root {
        let xdg_lock = root.join("tools.lock.json");
        if fs::symlink_metadata(&xdg_lock).is_ok() {
            return read_tools_lock_provider_path(&xdg_lock, provider);
        }
    }
    let missing_path = state_root
        .map(|root| root.join("tools.lock.json"))
        .unwrap_or(home_lock);
    Err(AfInvokeError {
        code: "tools_lock_missing",
        message: format!("Missing tools.lock.json at {}", missing_path.display()),
    })
}

pub(crate) async fn resolve_locked_provider_executable_with_env(
    home_dir: &Path,
    cwd: &Path,
    state_root_hint: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    publish_credential: Option<&PublishCredentialHandle>,
    provider: SupportedProvider,
) -> Result<PathBuf, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root_with_env(state_root_hint, state_root_env)?;
    let resolved_root = match explicit_root {
        Some(root) => Some(root),
        None => match resolve_af_launch(
            home_dir,
            cwd,
            None,
            af_bin_env,
            state_root_env,
            publish_credential.is_some(),
        )
        .await
        {
            Ok(launch) => launch.state_root,
            Err(err)
                if matches!(
                    err.code,
                    "state_root_resolution_failed" | "tools_lock_invalid"
                ) =>
            {
                return Err(err);
            }
            Err(_) => None,
        },
    };
    let xdg_root = if resolved_root.is_none() {
        default_xdg_af_state_root_if_locked().map(PathBuf::from)
    } else {
        None
    };
    resolve_locked_provider_from_roots(
        home_dir,
        resolved_root.as_deref(),
        xdg_root.as_deref(),
        provider,
    )
}

pub async fn resolve_locked_provider_executable_for_cwd(
    home_dir: &Path,
    cwd: &Path,
    state_root_hint: Option<&Path>,
    publish_credential: Option<&PublishCredentialHandle>,
    provider: SupportedProvider,
) -> Result<PathBuf, AfInvokeError> {
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    resolve_locked_provider_executable_with_env(
        home_dir,
        cwd,
        state_root_hint,
        af_bin_env.as_deref(),
        state_root_env.as_deref(),
        publish_credential,
        provider,
    )
    .await
}

fn read_env_var_opt(name: &str, err_code: &'static str) -> Result<Option<String>, AfInvokeError> {
    match std::env::var(name) {
        Ok(val) => Ok(Some(val)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(AfInvokeError {
            code: err_code,
            message: format!("{name} contains invalid Unicode"),
        }),
    }
}

fn validate_state_root_path(raw: &str, label: &str) -> Result<PathBuf, AfInvokeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AfInvokeError {
            code: "state_root_resolution_failed",
            message: format!("{label} must not be empty"),
        });
    }
    let p = PathBuf::from(trimmed);
    if !p.is_absolute() {
        return Err(AfInvokeError {
            code: "state_root_resolution_failed",
            message: format!("{label} must be an absolute path: {trimmed}"),
        });
    }
    Ok(p)
}

fn resolve_explicit_state_root_with_env(
    override_root: Option<&Path>,
    state_root_env: Option<&str>,
) -> Result<Option<PathBuf>, AfInvokeError> {
    if let Some(p) = override_root {
        let raw = p.to_str().ok_or_else(|| AfInvokeError {
            code: "state_root_resolution_failed",
            message: "stateRoot override must be valid UTF-8".to_string(),
        })?;
        return validate_state_root_path(raw, "stateRoot").map(Some);
    }
    if let Some(raw) = state_root_env {
        return validate_state_root_path(raw, "AGENT_FLOW_STATE_ROOT").map(Some);
    }
    Ok(None)
}

fn read_lockfile_if_present(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<Option<PathBuf>, AfInvokeError> {
    let home_lock = home_dir.join("tools.lock.json");
    if fs::symlink_metadata(&home_lock).is_ok() {
        return read_tools_lock_af_path(&home_lock).map(Some);
    }
    if let Some(root) = state_root_hint {
        let root_lock = root.join("tools.lock.json");
        if fs::symlink_metadata(&root_lock).is_ok() {
            return read_tools_lock_af_path(&root_lock).map(Some);
        }
    }
    Ok(None)
}

pub fn resolve_af_executable_with_env(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
) -> Result<PathBuf, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root_with_env(state_root_hint, state_root_env)?;
    let locked_exe = read_lockfile_if_present(home_dir, explicit_root.as_deref())?;
    if let Some(raw) = af_bin_env {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AfInvokeError {
                code: "tools_lock_invalid",
                message: "AF_BIN must not be empty".to_string(),
            });
        }
        let candidate = PathBuf::from(trimmed);
        verify_locked_executable(&candidate)?;
        if let Some(ref locked) = locked_exe
            && &candidate != locked
        {
            return Err(AfInvokeError {
                code: "tools_lock_invalid",
                message: format!(
                    "AF_BIN ({}) does not match tools.lock.json ({})",
                    candidate.display(),
                    locked.display()
                ),
            });
        }
        return Ok(candidate);
    }
    if let Some(locked) = locked_exe {
        return Ok(locked);
    }
    Err(AfInvokeError {
        code: "tools_lock_missing",
        message: format!(
            "Missing tools.lock.json at {} and AF_BIN is not set",
            home_dir.join("tools.lock.json").display()
        ),
    })
}

pub fn resolve_af_executable(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<PathBuf, AfInvokeError> {
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    resolve_af_executable_with_env(
        home_dir,
        state_root_hint,
        af_bin_env.as_deref(),
        state_root_env.as_deref(),
    )
}

async fn probe_state_root_once(
    af_exe: &Path,
    cwd: &Path,
    isolation_active: bool,
    timeout: Duration,
) -> Result<PathBuf, AfInvokeError> {
    let unresolved = |reason: String| AfInvokeError {
        code: "state_root_resolution_failed",
        message: format!(
            "Nara가 상태 저장 위치를 확인하지 못해 실행을 멈췄습니다. 까닭: {reason}. 잠시 뒤 다시 시도해 주세요."
        ),
    };
    let mut cmd = Command::new(af_exe);
    cmd.arg("state-root")
        .current_dir(cwd)
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    strip_publish_credential_env_with_isolation(&mut cmd, isolation_active);
    let child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: format!("Failed to invoke {}: {err}", af_exe.display()),
    })?;
    let out = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(err)) => {
            return Err(unresolved(format!(
                "af state-root 실행 결과 읽기 실패({err})"
            )));
        }
        Err(_) => {
            return Err(unresolved(format!(
                "af state-root 응답 시간 초과({}초)",
                timeout.as_secs()
            )));
        }
    };
    if !out.status.success() {
        let reason = match out.status.code() {
            Some(code) => format!("종료 코드 {code}"),
            None => "신호로 종료됨".to_string(),
        };
        return Err(unresolved(format!("af state-root 실패({reason})")));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let val: Value = serde_json::from_str(text.trim())
        .map_err(|_| unresolved("af state-root 출력 JSON 해석 실패".to_string()))?;
    let resolved = val
        .get("resolved")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unresolved("af state-root 출력에 resolved 경로 없음".to_string()))?;
    let p = PathBuf::from(resolved);
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(unresolved(
            "af state-root가 절대 경로를 돌려주지 않음".to_string(),
        ))
    }
}

async fn probe_state_root_from_af(
    af_exe: &Path,
    cwd: &Path,
    isolation_active: bool,
) -> Result<PathBuf, AfInvokeError> {
    if let Ok(path) =
        probe_state_root_once(af_exe, cwd, isolation_active, STATE_ROOT_PROBE_TIMEOUT).await
    {
        return Ok(path);
    }
    probe_state_root_once(af_exe, cwd, isolation_active, STATE_ROOT_PROBE_TIMEOUT * 4).await
}

fn is_secret_start_refusal(code: Option<i32>, stdout: &str) -> bool {
    if code != Some(2) {
        return false;
    }
    serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| {
            v.get("refused")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .as_deref()
        == Some("secret_shaped")
}

fn is_sensitive_cli_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "--token"
            | "--auth-token"
            | "--api-key"
            | "--apikey"
            | "--secret"
            | "--password"
            | "--passwd"
            | "--passphrase"
            | "--credential"
    )
}

fn redact_cli_arg(arg: &str, prev_was_secret_flag: bool) -> String {
    if prev_was_secret_flag {
        return redacted_marker(arg);
    }
    if let Some((flag, val)) = arg.split_once('=')
        && flag.starts_with('-')
    {
        let key_name = flag.trim_start_matches('-').replace('-', "_");
        if is_sensitive_cli_flag(flag) || is_sensitive_json_key(&key_name) {
            return format!("{flag}={}", redacted_marker(val));
        }
    }
    let redacted = redact_text_secrets_untruncated_json(arg);
    if inspect_text_for_persistence(&redacted) != SecretVerdict::Clean {
        return redacted_marker(arg);
    }
    redacted
}

fn redact_cli_argv(
    argv: &[String],
    code: Option<i32>,
    stdout: &str,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Vec<String> {
    if resolve_af_verb(argv) == Some("start") && is_secret_start_refusal(code, stdout) {
        return vec!["start".to_string(), "[redacted]".to_string()];
    }
    let mut out = Vec::with_capacity(argv.len());
    let mut prev_secret_flag = false;
    for arg in argv {
        let redacted = redact_cli_arg(arg, prev_secret_flag);
        out.push(match publish_credential {
            Some(cred) => cred.redact(&redacted),
            None => redacted,
        });
        prev_secret_flag = is_sensitive_cli_flag(arg);
    }
    out
}

fn append_af_call_audit(
    opts: &AfInvokeOptions<'_>,
    exe: &str,
    code: Option<i32>,
    stdout: &str,
) -> Result<(), AfInvokeError> {
    append_af_call_audit_with_limit(opts, exe, code, stdout, AF_CALLS_LOG_MAX_BYTES)
}

fn read_existing_audit_last_seq(log_path: &Path) -> Result<u64, AfInvokeError> {
    let raw = fs::read_to_string(log_path).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to read {}: {err}", log_path.display()),
    })?;
    let mut line_count = 0u64;
    let mut max_seq = 0u64;
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        line_count += 1;
        if let Ok(val) = serde_json::from_str::<Value>(line)
            && let Some(seq) = val.get("seq").and_then(Value::as_u64)
            && seq > max_seq
        {
            max_seq = seq;
        }
    }
    Ok(max_seq.max(line_count))
}

fn append_af_call_audit_with_limit(
    opts: &AfInvokeOptions<'_>,
    exe: &str,
    code: Option<i32>,
    stdout: &str,
    max_bytes: u64,
) -> Result<(), AfInvokeError> {
    let state_lock = AF_CALLS_LOG_STATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut states = state_lock.lock().map_err(|_| AfInvokeError {
        code: "af_audit_log_failed",
        message: "af-calls.jsonl mutex poisoned".to_string(),
    })?;
    let log_path = opts.home_dir.join("af-calls.jsonl");
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent).map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to create {}: {err}", parent.display()),
        })?;
    }
    let (mut current_len, last_seq) = match fs::metadata(&log_path) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(AfInvokeError {
                    code: "af_audit_log_failed",
                    message: format!("{} is a directory", log_path.display()),
                });
            }
            let len = meta.len();
            let seq = match states.get(&log_path) {
                Some(cached) if cached.last_len == len => cached.last_seq,
                _ => read_existing_audit_last_seq(&log_path)?,
            };
            (len, seq)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let rotated = opts.home_dir.join("af-calls.jsonl.1");
            let backup_seq = match fs::metadata(&rotated) {
                Ok(meta) if meta.is_file() => read_existing_audit_last_seq(&rotated)?,
                _ => 0,
            };
            (0, backup_seq)
        }
        Err(err) => {
            return Err(AfInvokeError {
                code: "af_audit_log_failed",
                message: format!("Failed to stat {}: {err}", log_path.display()),
            });
        }
    };
    let seq = last_seq + 1;
    let redacted_argv = redact_cli_argv(opts.argv, code, stdout, opts.publish_credential);
    let mut redacted_exe = redact_text_secrets_untruncated_json(exe);
    if inspect_text_for_persistence(&redacted_exe) != SecretVerdict::Clean {
        redacted_exe = redacted_marker(exe);
    }
    if let Some(cred) = opts.publish_credential {
        redacted_exe = cred.redact(&redacted_exe);
    }
    let entry = json!({
        "seq": seq,
        "kind": opts.kind.as_str(),
        "argv": redacted_argv,
        "exe": redacted_exe,
        "code": code,
        "human": opts.human,
    });
    let mut line = serde_json::to_string(&entry).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to serialize af-calls.jsonl entry: {err}"),
    })?;
    line.push('\n');
    let line_len = line.len() as u64;
    if current_len > 0 && max_bytes > 0 && current_len.saturating_add(line_len) > max_bytes {
        let rotated = opts.home_dir.join("af-calls.jsonl.1");
        fs::rename(&log_path, &rotated).map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to rotate {}: {err}", log_path.display()),
        })?;
        current_len = 0;
    }
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|err| AfInvokeError {
            code: "af_audit_log_failed",
            message: format!("Failed to open {}: {err}", log_path.display()),
        })?;
    f.write_all(line.as_bytes()).map_err(|err| AfInvokeError {
        code: "af_audit_log_failed",
        message: format!("Failed to write {}: {err}", log_path.display()),
    })?;
    states.insert(
        log_path,
        AfAuditLogState {
            last_seq: seq,
            last_len: current_len + line_len,
        },
    );
    Ok(())
}

pub fn default_xdg_af_state_root_if_locked_from(
    xdg_state_home: Option<&str>,
    user_home: Option<&str>,
) -> Option<String> {
    let base = xdg_state_home
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("agent-flow"))
        .or_else(|| {
            user_home
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local").join("state").join("agent-flow"))
        })?;
    fs::symlink_metadata(base.join("tools.lock.json"))
        .ok()
        .map(|_| base.display().to_string())
}

fn default_xdg_af_state_root_if_locked() -> Option<String> {
    let xdg = std::env::var("XDG_STATE_HOME").ok();
    let home = std::env::var("HOME").ok();
    default_xdg_af_state_root_if_locked_from(xdg.as_deref(), home.as_deref())
}

pub fn resolve_af_executable_with_default_xdg(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<PathBuf, AfInvokeError> {
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    let effective_state_root_env = if state_root_hint.is_none()
        && state_root_env.is_none()
        && af_bin_env.is_none()
        && fs::symlink_metadata(home_dir.join("tools.lock.json")).is_err()
    {
        default_xdg_af_state_root_if_locked()
    } else {
        state_root_env
    };
    resolve_af_executable_with_env(
        home_dir,
        state_root_hint,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
    )
}

pub(crate) fn read_effective_af_env(
    home_dir: &Path,
    state_root_override: Option<&Path>,
) -> Result<(Option<String>, Option<String>), AfInvokeError> {
    let af_bin_env = read_env_var_opt("AF_BIN", "tools_lock_invalid")?;
    let state_root_env = read_env_var_opt("AGENT_FLOW_STATE_ROOT", "state_root_resolution_failed")?;
    let effective_state_root_env = if state_root_override.is_none()
        && state_root_env.is_none()
        && af_bin_env.is_none()
        && fs::symlink_metadata(home_dir.join("tools.lock.json")).is_err()
    {
        default_xdg_af_state_root_if_locked()
    } else {
        state_root_env
    };
    Ok((af_bin_env, effective_state_root_env))
}

pub async fn invoke_af_with_options(
    opts: AfInvokeOptions<'_>,
) -> Result<AfInvokeResult, AfInvokeError> {
    invoke_af_with_options_and_stdin(opts, None).await
}

pub async fn invoke_af_with_options_and_stdin(
    opts: AfInvokeOptions<'_>,
    stdin_bytes: Option<&[u8]>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let _start = super::queue_start::track_start(opts.argv);
    let (af_bin_env, effective_state_root_env) =
        read_effective_af_env(opts.home_dir, opts.state_root_override)?;
    let launch = resolve_af_launch(
        opts.home_dir,
        opts.cwd,
        opts.state_root_override,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
        opts.publish_credential.is_some(),
    )
    .await?;
    run_af_with_launch(opts, launch, stdin_bytes).await
}

pub(crate) async fn resolve_af_launch_for_probe_with_env(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    isolation_active: bool,
) -> Result<(PathBuf, Option<PathBuf>), AfInvokeError> {
    let launch = resolve_af_launch(
        home_dir,
        cwd,
        state_root_override,
        af_bin_env,
        state_root_env,
        isolation_active,
    )
    .await?;
    Ok((launch.exe_path, launch.state_root))
}

pub(crate) async fn resolve_af_launch_for_probe(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    isolation_active: bool,
) -> Result<(PathBuf, Option<PathBuf>), AfInvokeError> {
    let (af_bin_env, effective_state_root_env) =
        read_effective_af_env(home_dir, state_root_override)?;
    resolve_af_launch_for_probe_with_env(
        home_dir,
        cwd,
        state_root_override,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
        isolation_active,
    )
    .await
}

struct AfLaunch {
    exe_path: PathBuf,
    state_root: Option<PathBuf>,
}

async fn resolve_af_launch(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
    isolation_active: bool,
) -> Result<AfLaunch, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root_with_env(state_root_override, state_root_env)?;
    let mut exe_path = resolve_af_executable_with_env(
        home_dir,
        explicit_root.as_deref(),
        af_bin_env,
        state_root_env,
    )?;
    let state_root = match explicit_root {
        Some(r) => Some(r),
        None => {
            let probed = probe_state_root_from_af(&exe_path, cwd, isolation_active).await?;
            exe_path = resolve_af_executable_with_env(
                home_dir,
                Some(&probed),
                af_bin_env,
                state_root_env,
            )?;
            Some(probed)
        }
    };
    Ok(AfLaunch {
        exe_path,
        state_root,
    })
}

pub async fn invoke_af_with_env(
    opts: AfInvokeOptions<'_>,
    af_bin_env: Option<&str>,
    state_root_env: Option<&str>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let launch = resolve_af_launch(
        opts.home_dir,
        opts.cwd,
        opts.state_root_override,
        af_bin_env,
        state_root_env,
        opts.publish_credential.is_some(),
    )
    .await?;
    run_af_with_launch(opts, launch, None).await
}

async fn run_af_with_launch(
    opts: AfInvokeOptions<'_>,
    launch: AfLaunch,
    stdin_bytes: Option<&[u8]>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let publish_credential = opts.publish_credential;
    let AfLaunch {
        exe_path,
        state_root,
    } = launch;
    let exe_str = exe_path.display().to_string();

    let mut cmd = Command::new(&exe_path);
    cmd.args(opts.argv)
        .current_dir(opts.cwd)
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    strip_publish_credential_env_with_isolation(&mut cmd, publish_credential.is_some());
    if let Some(ref root) = state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", root);
    }
    if opts.human {
        cmd.env("AF_HUMAN_SURFACE", "1");
    } else {
        cmd.env_remove("AF_HUMAN_SURFACE");
    }
    if is_publish_af_call(opts.kind, opts.argv)
        && let Some(cred) = publish_credential
    {
        cred.apply_to_command(&mut cmd);
    }

    let mut child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: redact_error_message(
            format!("Failed to invoke {exe_str}: {err}"),
            publish_credential,
        ),
    })?;

    let stdin_task = if let Some(payload) = stdin_bytes {
        let mut stdin_pipe = child.stdin.take();
        let owned = payload.to_vec();
        Some(tokio::spawn(async move {
            if let Some(ref mut pipe) = stdin_pipe {
                let _ = pipe.write_all(&owned).await;
                let _ = pipe.shutdown().await;
            }
        }))
    } else {
        None
    };

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let timeout_dur = opts
        .timeout_override
        .unwrap_or_else(|| default_af_timeout(opts.kind, opts.argv));
    let kill_grace = opts.kill_grace_override.unwrap_or(AF_KILL_GRACE);

    let (code, timed_out) = match tokio::time::timeout(timeout_dur, child.wait()).await {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(err)) => {
            return Err(AfInvokeError {
                code: "af_invoke_failed",
                message: redact_error_message(
                    format!("af process error: {err}"),
                    publish_credential,
                ),
            });
        }
        Err(_) => {
            if let Some(pid) = child.id() {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
            match tokio::time::timeout(kill_grace, child.wait()).await {
                Ok(Ok(status)) => (status.code(), true),
                _ => {
                    let _ = child.kill().await;
                    let status = child.wait().await.ok();
                    (status.and_then(|s| s.code()), true)
                }
            }
        }
    };

    if let Some(task) = stdin_task {
        let _ = task.await;
    }
    let raw_stdout = stdout_task.await.unwrap_or_default();
    let raw_stderr = if timed_out {
        let collected = stderr_task.await.unwrap_or_default();
        if collected.is_empty() {
            "Timed out".to_string()
        } else {
            collected
        }
    } else {
        stderr_task.await.unwrap_or_default()
    };
    let (stdout, stderr) = match publish_credential {
        Some(cred) => (cred.redact(&raw_stdout), cred.redact(&raw_stderr)),
        None => (raw_stdout, raw_stderr),
    };

    append_af_call_audit(&opts, &exe_str, code, &stdout)?;

    Ok(AfInvokeResult {
        code,
        stdout,
        stderr,
        timed_out,
        exe: exe_str,
    })
}

pub struct AfStreamChild {
    pub child: tokio::process::Child,
    pub exe: String,
    home_dir: PathBuf,
    argv: Vec<String>,
    kind: AfCallKind,
    human: bool,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    audit_recorded: bool,
}

impl AfStreamChild {
    pub fn record_audit(&mut self, code: Option<i32>) -> Result<(), AfInvokeError> {
        if self.audit_recorded {
            return Ok(());
        }
        self.audit_recorded = true;
        let opts = AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd: &self.home_dir,
            argv: &self.argv,
            kind: self.kind,
            human: self.human,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        };
        append_af_call_audit(&opts, &self.exe, code, "")
    }
}

pub async fn spawn_af_streaming(
    home_dir: &Path,
    cwd: &Path,
    argv: &[String],
    kind: AfCallKind,
    human: bool,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
) -> Result<AfStreamChild, AfInvokeError> {
    let (af_bin_env, effective_state_root_env) = read_effective_af_env(home_dir, None)?;
    let launch = resolve_af_launch(
        home_dir,
        cwd,
        None,
        af_bin_env.as_deref(),
        effective_state_root_env.as_deref(),
        publish_credential.is_some(),
    )
    .await?;
    let exe_str = launch.exe_path.display().to_string();
    let mut cmd = Command::new(&launch.exe_path);
    cmd.args(argv)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    strip_publish_credential_env_with_isolation(&mut cmd, publish_credential.is_some());
    if let Some(ref root) = launch.state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", root);
    }
    if human {
        cmd.env("AF_HUMAN_SURFACE", "1");
    } else {
        cmd.env_remove("AF_HUMAN_SURFACE");
    }
    let child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: redact_error_message(
            format!("Failed to invoke {exe_str}: {err}"),
            publish_credential.as_deref(),
        ),
    })?;
    Ok(AfStreamChild {
        child,
        exe: exe_str,
        home_dir: home_dir.to_path_buf(),
        argv: argv.to_vec(),
        kind,
        human,
        publish_credential,
        audit_recorded: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerAutonomyPreset {
    Interactive,
    WorkspaceAuto,
    FullBypass,
}

impl WorkerAutonomyPreset {
    pub const fn from_bot_autonomy_level(level: AutonomyLevel) -> Self {
        match level {
            AutonomyLevel::L0 | AutonomyLevel::L1 => Self::Interactive,
            AutonomyLevel::L2 | AutonomyLevel::L3 => Self::WorkspaceAuto,
        }
    }

    pub fn from_project_autonomy(raw: Option<&str>) -> Self {
        match normalize_autonomy_level(raw) {
            Some("auto") => Self::WorkspaceAuto,
            Some("full") => Self::FullBypass,
            _ => Self::Interactive,
        }
    }

    pub const fn exec_args(self, provider: SupportedProvider) -> &'static [&'static str] {
        match (self, provider) {
            (Self::Interactive, _) => &[],
            (Self::WorkspaceAuto, SupportedProvider::Claude) => &["--permission-mode", "auto"],
            (Self::WorkspaceAuto, SupportedProvider::Codex) => &[
                "-c",
                "sandbox_mode=\"workspace-write\"",
                "-c",
                "approval_policy=\"never\"",
            ],
            (Self::FullBypass, SupportedProvider::Claude) => &["--dangerously-skip-permissions"],
            (Self::FullBypass, SupportedProvider::Codex) => {
                &["--dangerously-bypass-approvals-and-sandbox"]
            }
            (_, SupportedProvider::Agy) => &[],
            #[cfg(feature = "synthetic-provider")]
            _ => &[],
        }
    }
}

pub(crate) fn start_provider_from_argv(argv: &[String]) -> SupportedProvider {
    let mut i = 0usize;
    while i < argv.len() {
        if argv[i] == "--provider"
            && let Some(raw) = argv.get(i + 1)
            && let Ok(provider) = SupportedProvider::from_id(raw)
        {
            return provider;
        }
        if let Some(raw) = argv[i].strip_prefix("--provider=")
            && let Ok(provider) = SupportedProvider::from_id(raw)
        {
            return provider;
        }
        i += 1;
    }
    SupportedProvider::Claude
}

pub(crate) fn with_host_arg(mut argv: Vec<String>, host_id: &str) -> Vec<String> {
    let at = argv
        .iter()
        .position(|a| a == "--origin")
        .map_or(argv.len().min(1), |i| (i + 2).min(argv.len()));
    argv.splice(at..at, ["--host".to_string(), host_id.to_string()]);
    argv
}

pub(crate) fn with_exec_args(mut argv: Vec<String>, exec_args: &[&str]) -> Vec<String> {
    if exec_args.is_empty() {
        return argv;
    }
    let at = argv
        .iter()
        .position(|a| a == "--host")
        .map(|i| (i + 2).min(argv.len()))
        .or_else(|| {
            argv.iter()
                .position(|a| a == "--origin")
                .map(|i| (i + 2).min(argv.len()))
        })
        .unwrap_or_else(|| argv.len().min(1));
    let pairs = exec_args
        .iter()
        .flat_map(|arg| ["--exec-arg".to_string(), (*arg).to_string()]);
    argv.splice(at..at, pairs);
    argv
}

pub(crate) fn worker_pin_from_start_body(body: &Value, argv: &[String]) -> Option<GradeDModelSpec> {
    let model = non_empty_body_str(body, &["model"])
        .map(|m| m.strip_prefix("worker=").unwrap_or(m))
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default") && !m.contains('='))?;
    let effort = non_empty_body_str(body, &["effort"])
        .map(|e| e.strip_prefix("worker=").unwrap_or(e))
        .filter(|e| !e.is_empty() && !e.contains('='))
        .map(ToString::to_string);
    Some(GradeDModelSpec {
        provider: start_provider_from_argv(argv).id().to_string(),
        model: model.to_string(),
        effort,
    })
}

fn grade_d_error_to_refusal(err: GradeDPresetError) -> (&'static str, String) {
    let code = match err {
        GradeDPresetError::UnsupportedAfCodingProvider { .. } => "unsupported_af_coding_provider",
        _ => "invalid_request",
    };
    (code, err.to_string())
}

fn normalize_worker_effort_value(raw: &str) -> Result<&str, (&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err((
            "invalid_request",
            "`effort` 값은 비워 둘 수 없습니다.".to_string(),
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("worker=") {
        if rest.is_empty() || rest.contains('=') {
            return Err((
                "invalid_request",
                "`effort`에는 `worker=` 말고 다른 역할이나 중복 접두사를 붙일 수 없습니다."
                    .to_string(),
            ));
        }
        Ok(rest)
    } else if trimmed.contains('=') {
        Err((
            "invalid_request",
            "`effort`에는 `worker=` 말고 다른 역할을 붙일 수 없습니다.".to_string(),
        ))
    } else {
        Ok(trimmed)
    }
}

pub(crate) struct FactoryStageOverrideParams<'a> {
    pub(crate) home_dir: &'a Path,
    pub(crate) repo_path: &'a Path,
    pub(crate) state_root_override: Option<&'a Path>,
    pub(crate) isolation_active: bool,
    pub(crate) probe: &'a super::cli_capabilities::AfCliCapabilityProbe,
    pub(crate) composition: Option<&'a str>,
    pub(crate) provider: Option<&'a str>,
}

pub(crate) async fn apply_factory_stage_overrides(
    params: FactoryStageOverrideParams<'_>,
    argv: Vec<String>,
) -> Result<Vec<String>, (&'static str, String)> {
    let Some(comp) = params.composition.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(argv);
    };
    let settings = af_desk_db::read_settings_json(params.home_dir);
    let known_steps =
        super::compositions::resolve_composition_step_ids(params.home_dir, params.repo_path, comp)
            .await;
    let mut body = serde_json::Map::new();
    body.insert("composition".to_string(), json!(comp));
    if let Some(prov) = params.provider.map(str::trim).filter(|s| !s.is_empty()) {
        body.insert("provider".to_string(), json!(prov));
    }
    let overrides = parse_stage_model_overrides(
        &Value::Object(body),
        &settings,
        known_steps.as_deref(),
        false,
        &|_, _| None,
    )?;
    if overrides.is_empty() {
        return Ok(argv);
    }
    let launch = resolve_af_launch_for_probe(
        params.home_dir,
        params.repo_path,
        params.state_root_override,
        params.isolation_active,
    )
    .await
    .map_err(|err| ("capability_unavailable", err.message))?;
    let caps = params
        .probe
        .probe_or_cached_with_launch(
            params.home_dir,
            params.repo_path,
            &launch.0,
            launch.1.as_deref(),
            params.isolation_active,
        )
        .await;
    let Some(syntax) = caps.stage_model_syntax.filter(|_| {
        caps.executable_path == launch.0 && caps.stage_models == FeatureSupport::Supported
    }) else {
        return Err((
            "capability_unavailable",
            "Configured workflow step overrides require verified af.stage_models support before factory start.".to_string(),
        ));
    };
    if overrides
        .values()
        .any(|entry| entry.effort.as_deref() == Some("max"))
        && caps.effort_max != FeatureSupport::Supported
    {
        return Err((
            "capability_unavailable",
            "Configured workflow step effort=max requires verified af.effort_max support before factory start.".to_string(),
        ));
    }
    if overrides
        .values()
        .any(|entry| entry.provider == SupportedProvider::Codex)
    {
        return Err((
            super::start_model::MANAGED_COST_UNOBSERVED,
            "codex 관리 모드 워커는 비용을 관측하지 않아 단계별 모델 factory start를 부르지 않았습니다.".to_string(),
        ));
    }
    for entry in overrides.values() {
        crate::policy_shadow::enforce_af_start_policy_with_stop(
            af_policy::StopInput {
                host_mode: crate::config::HostMode::Normal,
                estop: false,
                scope_paused: false,
                project_paused: false,
            },
            params.home_dir,
            Some(entry.provider.id()),
            Some(entry.model.as_str()),
            Some(params.repo_path),
        )
        .map_err(|reason| ("policy_denied", format!("{reason:?}")))?;
    }
    Ok(apply_stage_model_overrides(argv, &overrides, syntax))
}

fn strip_worker_model_effort_flags(argv: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut iter = argv.into_iter().peekable();
    while let Some(arg) = iter.next() {
        let is_worker_flag = (matches!(arg.as_str(), "--model" | "--effort")
            && iter.peek().is_some_and(|v| v.starts_with("worker=")))
            || (arg == "--effort" && iter.peek().is_some_and(|v| v.eq_ignore_ascii_case("max")));
        if is_worker_flag {
            iter.next();
            continue;
        }
        let is_eq_worker_flag = arg
            .strip_prefix("--effort=")
            .is_some_and(|v| v.starts_with("worker=") || v.eq_ignore_ascii_case("max"))
            || arg
                .strip_prefix("--model=")
                .is_some_and(|v| v.starts_with("worker="));
        if !is_eq_worker_flag {
            out.push(arg);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StageModelOverride {
    provider: SupportedProvider,
    model: String,
    effort: Option<String>,
}

fn is_valid_stage_id(stage_id: &str) -> bool {
    !stage_id.is_empty()
        && stage_id != "worker"
        && !stage_id.starts_with('-')
        && stage_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_valid_stage_effort(effort: &str) -> bool {
    !effort.is_empty()
        && effort.len() <= 32
        && !effort.starts_with('-')
        && effort
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn validate_stage_model_entry(
    stage_id: &str,
    provider_raw: Option<&str>,
    model_raw: Option<&str>,
    effort_raw: Option<&str>,
    require_discovered: bool,
    resolve: &dyn Fn(SupportedProvider, &str) -> Option<String>,
) -> Result<StageModelOverride, (&'static str, String)> {
    if !is_valid_stage_id(stage_id) {
        return Err((
            "invalid_request",
            format!("Invalid stage id '{stage_id}' for stageModels"),
        ));
    }
    let provider = provider_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| SupportedProvider::from_id(raw).ok())
        .ok_or_else(|| {
            (
                "invalid_request",
                format!("Stage '{stage_id}' requires a known provider"),
            )
        })?;
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err((
            "invalid_request",
            format!(
                "Stage '{stage_id}' provider '{}' does not support af coding delegation",
                provider.id()
            ),
        ));
    }
    let raw_model = model_raw
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
        .ok_or_else(|| {
            (
                "invalid_request",
                format!("Stage '{stage_id}' requires a non-empty model"),
            )
        })?;
    if raw_model.contains('=') || raw_model.contains(':') {
        return Err((
            "invalid_request",
            format!("Stage '{stage_id}' model must not contain '=' or ':'"),
        ));
    }
    let resolved_model = match resolve(provider, raw_model) {
        Some(model) => model,
        None if !require_discovered => raw_model.to_string(),
        None => {
            return Err((
                "invalid_request",
                format!(
                    "Stage '{stage_id}' model '{raw_model}' is not in discovered models for provider '{}'",
                    provider.id()
                ),
            ));
        }
    };
    if !is_valid_managed_worker_model_name(&resolved_model) {
        return Err((
            "invalid_request",
            format!("Stage '{stage_id}' model '{resolved_model}' is invalid"),
        ));
    }
    let effort = match effort_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            if !is_valid_stage_effort(raw) {
                return Err((
                    "invalid_request",
                    format!("Stage '{stage_id}' effort '{raw}' is invalid"),
                ));
            }
            Some(raw.to_ascii_lowercase())
        }
        None => None,
    };
    Ok(StageModelOverride {
        provider,
        model: resolved_model,
        effort,
    })
}

fn parse_stage_model_overrides(
    body: &Value,
    settings: &Value,
    known_steps: Option<&[String]>,
    require_discovered: bool,
    resolve: &dyn Fn(SupportedProvider, &str) -> Option<String>,
) -> Result<BTreeMap<String, StageModelOverride>, (&'static str, String)> {
    let default_provider = non_empty_body_str(body, &["provider"]);
    let flow_key_opt = non_empty_body_str(body, &["composition", "flow"]);
    let explicit_field = body.get("stageModels").or_else(|| body.get("stage_models"));
    if let Some(val) = explicit_field
        && !val.is_null()
    {
        let Some(map) = val.as_object() else {
            return Err((
                "invalid_request",
                "Field 'stageModels' must be an object".to_string(),
            ));
        };
        if !map.is_empty() && known_steps.is_none() {
            return Err((
                "invalid_request",
                "Field 'stageModels' requires a valid known or custom composition to verify stage ids".to_string(),
            ));
        }
        let mut out = BTreeMap::new();
        for (raw_stage, spec) in map {
            let stage_id = raw_stage.trim();
            if let Some(allowed_steps) = known_steps
                && !allowed_steps.iter().any(|s| s == stage_id)
            {
                return Err((
                    "invalid_request",
                    format!(
                        "Unknown stage id '{stage_id}' for composition '{}'",
                        flow_key_opt.unwrap_or("")
                    ),
                ));
            }
            let entry = match spec {
                Value::String(model) => validate_stage_model_entry(
                    stage_id,
                    default_provider,
                    Some(model),
                    None,
                    require_discovered,
                    resolve,
                )?,
                Value::Object(obj) => {
                    let provider_raw = obj
                        .get("provider")
                        .and_then(Value::as_str)
                        .or(default_provider);
                    let model_raw = obj.get("model").and_then(Value::as_str);
                    let effort_raw = obj.get("effort").and_then(Value::as_str);
                    validate_stage_model_entry(
                        stage_id,
                        provider_raw,
                        model_raw,
                        effort_raw,
                        require_discovered,
                        resolve,
                    )?
                }
                _ => {
                    return Err((
                        "invalid_request",
                        format!("Stage '{stage_id}' entry must be a string or object"),
                    ));
                }
            };
            if out.insert(stage_id.to_string(), entry).is_some() {
                return Err((
                    "invalid_request",
                    format!("Duplicate stage id '{stage_id}' in stageModels"),
                ));
            }
        }
        return Ok(out);
    }

    let Some(flow_key) = non_empty_body_str(body, &["composition", "flow"]) else {
        return Ok(BTreeMap::new());
    };
    let norm_key = crate::session_runner::normalize_workflow_default_key(flow_key);
    let Some(wf_map) = settings
        .pointer("/af/workflowDefaults")
        .and_then(Value::as_object)
    else {
        return Ok(BTreeMap::new());
    };
    let Some(wf_entry) = wf_map.get(&norm_key).or_else(|| {
        wf_map
            .iter()
            .find(|(k, _)| crate::session_runner::normalize_workflow_default_key(k) == norm_key)
            .map(|(_, v)| v)
    }) else {
        return Ok(BTreeMap::new());
    };
    let Some(steps_obj) = wf_entry.get("steps").and_then(Value::as_object) else {
        return Ok(BTreeMap::new());
    };
    let step_ids: Vec<String> = steps_obj.keys().cloned().collect();
    if step_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let (_, resolved_steps) = crate::session_runner::resolve_workflow_models(
        settings,
        flow_key,
        &step_ids,
        default_provider,
    );
    let mut out = BTreeMap::new();
    for (stage_id, step) in resolved_steps {
        if step.inherited {
            continue;
        }
        let Some(model) = step.model.as_deref() else {
            continue;
        };
        let entry = validate_stage_model_entry(
            stage_id.trim(),
            Some(&step.provider),
            Some(model),
            step.effort.as_deref(),
            require_discovered,
            resolve,
        )?;
        out.insert(stage_id, entry);
    }
    Ok(out)
}

fn requested_effort_is_max(body: &Value, argv: &[String]) -> bool {
    if let Some(effort) = non_empty_body_str(body, &["effort"]) {
        let val = effort.strip_prefix("worker=").unwrap_or(effort);
        if val.eq_ignore_ascii_case("max") {
            return true;
        }
    }
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--effort"
            && let Some(val) = iter.next()
        {
            let level = val.split_once('=').map_or(val.as_str(), |(_, rhs)| rhs);
            if level.eq_ignore_ascii_case("max") {
                return true;
            }
        } else if let Some(val) = arg.strip_prefix("--effort=") {
            let level = val.split_once('=').map_or(val, |(_, rhs)| rhs);
            if level.eq_ignore_ascii_case("max") {
                return true;
            }
        }
    }
    false
}

fn apply_effort_max_syntax(mut argv: Vec<String>, syntax: EffortMaxSyntax) -> Vec<String> {
    let mut i = 0;
    while i < argv.len() {
        if argv[i] == "--effort" && i + 1 < argv.len() {
            let val = &argv[i + 1];
            let is_worker_max = val.eq_ignore_ascii_case("max")
                || val
                    .strip_prefix("worker=")
                    .is_some_and(|rhs| rhs.eq_ignore_ascii_case("max"));
            if is_worker_max {
                argv[i + 1] = match syntax {
                    EffortMaxSyntax::RolePrefixed => "worker=max".to_string(),
                    EffortMaxSyntax::Plain => "max".to_string(),
                };
            }
            i += 2;
            continue;
        }
        if let Some(val) = argv[i].strip_prefix("--effort=") {
            let is_worker_max = val.eq_ignore_ascii_case("max")
                || val
                    .strip_prefix("worker=")
                    .is_some_and(|rhs| rhs.eq_ignore_ascii_case("max"));
            if is_worker_max {
                argv[i] = match syntax {
                    EffortMaxSyntax::RolePrefixed => "--effort=worker=max".to_string(),
                    EffortMaxSyntax::Plain => "--effort=max".to_string(),
                };
            }
        }
        i += 1;
    }
    argv
}

fn apply_stage_model_overrides(
    mut argv: Vec<String>,
    overrides: &BTreeMap<String, StageModelOverride>,
    syntax: StageModelSyntax,
) -> Vec<String> {
    let mut extra = Vec::new();
    for (stage_id, entry) in overrides {
        let model_flag = match syntax {
            StageModelSyntax::StageModelFlag => "--stage-model",
            StageModelSyntax::ModelRolePrefix => "--model",
        };
        extra.push(model_flag.to_string());
        extra.push(format!(
            "{stage_id}={}:{}",
            entry.provider.id(),
            entry.model
        ));
        if let Some(ref effort) = entry.effort {
            let effort_flag = match syntax {
                StageModelSyntax::StageModelFlag => "--stage-effort",
                StageModelSyntax::ModelRolePrefix => "--effort",
            };
            extra.push(effort_flag.to_string());
            extra.push(format!("{stage_id}={effort}"));
        }
    }
    let at = argv
        .iter()
        .position(|a| a == "--host")
        .map(|i| (i + 2).min(argv.len()))
        .or_else(|| {
            argv.iter()
                .position(|a| a == "--origin")
                .map(|i| (i + 2).min(argv.len()))
        })
        .unwrap_or_else(|| argv.len().min(1));
    argv.splice(at..at, extra);
    argv
}

pub(crate) fn apply_af_start_worker_pin_for_host(
    argv: Vec<String>,
    pin: Option<&GradeDModelSpec>,
    managed: bool,
    class_b_off: bool,
    is_macos: bool,
) -> Result<Vec<String>, (&'static str, String)> {
    let Some(spec) = pin else {
        return Ok(argv);
    };
    if managed || !is_macos {
        return Ok(argv);
    }
    match build_grade_d_exec_args_with_passthrough(spec, class_b_off)
        .map_err(grade_d_error_to_refusal)?
    {
        GradeDExecResolution::BypassedByClassBOff => Ok(argv),
        GradeDExecResolution::Pinned(pinned) => {
            let mut argv = strip_worker_model_effort_flags(argv);
            let at = argv
                .iter()
                .rposition(|a| a == "--exec-arg")
                .map(|i| (i + 2).min(argv.len()))
                .or_else(|| {
                    argv.iter()
                        .position(|a| a == "--host")
                        .map(|i| (i + 2).min(argv.len()))
                })
                .or_else(|| {
                    argv.iter()
                        .position(|a| a == "--origin")
                        .map(|i| (i + 2).min(argv.len()))
                })
                .unwrap_or_else(|| argv.len().min(1));
            argv.splice(at..at, pinned.exec_arg_pairs);
            Ok(argv)
        }
    }
}

pub(crate) fn apply_af_start_worker_pin(
    argv: Vec<String>,
    pin: Option<&GradeDModelSpec>,
    managed: bool,
    class_b_off: bool,
) -> Result<Vec<String>, (&'static str, String)> {
    apply_af_start_worker_pin_for_host(argv, pin, managed, class_b_off, cfg!(target_os = "macos"))
}

pub(crate) async fn resolve_project_autonomy_for_af_start(
    db: &Arc<DeskDb>,
    project_arg: &str,
    cwd: &Path,
) -> Option<String> {
    let pid = project_arg.trim().to_string();
    let cwd_owned = cwd.to_path_buf();
    run_db(db, move |d| {
        if !pid.is_empty()
            && let Ok(proj) = d.get_project(&pid)
        {
            return Ok(proj.autonomy);
        }
        let target_canon = fs::canonicalize(&cwd_owned).unwrap_or(cwd_owned);
        let projects = d.list_projects(false)?;
        for proj in projects {
            let proj_canon =
                fs::canonicalize(&proj.path).unwrap_or_else(|_| PathBuf::from(&proj.path));
            if proj_canon == target_canon {
                return Ok(proj.autonomy);
            }
        }
        Ok(None)
    })
    .await
    .ok()
    .flatten()
}

fn parse_host_id(stdout: &str) -> Option<String> {
    let trimmed = stdout.trim();
    let canonical = uuid::Uuid::parse_str(trimmed)
        .ok()?
        .hyphenated()
        .to_string();
    (canonical == trimmed).then_some(canonical)
}

fn cached_host_id(key: &(PathBuf, PathBuf)) -> Option<String> {
    DESK_HOST_IDS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|guard| guard.get(key).cloned())
}

fn remember_host_id(key: (PathBuf, PathBuf), id: &str) {
    if let Ok(mut guard) = DESK_HOST_IDS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        guard.insert(key, id.to_string());
    }
}

pub async fn desk_host_id(
    home_dir: &Path,
    cwd: &Path,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Option<String> {
    desk_host_id_with_state_root(home_dir, cwd, None, publish_credential).await
}

pub async fn desk_host_id_with_state_root(
    home_dir: &Path,
    cwd: &Path,
    state_root_override: Option<&Path>,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Option<String> {
    let (af_bin_env, state_root_env) = read_effective_af_env(home_dir, state_root_override).ok()?;
    let launch = resolve_af_launch(
        home_dir,
        cwd,
        state_root_override,
        af_bin_env.as_deref(),
        state_root_env.as_deref(),
        publish_credential.is_some(),
    )
    .await
    .ok()?;
    let key = launch
        .state_root
        .clone()
        .map(|root| (launch.exe_path.clone(), root));
    if let Some(id) = key.as_ref().and_then(cached_host_id) {
        return Some(id);
    }
    let argv = ["host".to_string(), "id".to_string()];
    let out = run_af_with_launch(
        AfInvokeOptions {
            home_dir,
            cwd,
            argv: &argv,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override,
            publish_credential,
        },
        launch,
        None,
    )
    .await
    .ok()?;
    if out.timed_out || out.code != Some(0) {
        return None;
    }
    let id = parse_host_id(&out.stdout)?;
    if let Some(key) = key {
        remember_host_id(key, &id);
    }
    Some(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeExecRole {
    Worker,
    Pm,
    Orchestrator,
}

impl ScopeExecRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Pm => "pm",
            Self::Orchestrator => "orchestrator",
        }
    }
}

pub fn role_scope_exec_argv(
    role: ScopeExecRole,
    project: &str,
    status_file: Option<&Path>,
    argv: &[String],
) -> Option<Vec<String>> {
    if role == ScopeExecRole::Worker {
        return None;
    }
    let bad_value =
        |v: &str| v.trim().is_empty() || v.starts_with('-') || v.chars().any(char::is_control);
    if bad_value(project) {
        return None;
    }
    if status_file.is_some_and(|f| bad_value(&f.display().to_string())) {
        return None;
    }
    let program = argv.first()?;
    if program.trim().is_empty() || program.starts_with('-') {
        return None;
    }
    let mut out: Vec<String> = [
        "scope",
        "exec",
        "--role",
        role.as_str(),
        "--project",
        project,
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    if let Some(status_file) = status_file {
        out.push("--status-file".to_string());
        out.push(status_file.display().to_string());
    }
    out.push("--".to_string());
    out.extend(argv.iter().cloned());
    Some(out)
}

pub fn scope_exec_argv(
    run: &str,
    task: Option<&str>,
    attempt: u64,
    status_file: &Path,
    argv: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = [
        "scope",
        "exec",
        "--run",
        run,
        "--role",
        ScopeExecRole::Worker.as_str(),
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();
    if let Some(task) = task {
        out.push("--task".to_string());
        out.push(task.to_string());
    }
    out.push("--attempt".to_string());
    out.push(attempt.to_string());
    out.push("--status-file".to_string());
    out.push(status_file.display().to_string());
    out.push("--".to_string());
    out.extend(argv.iter().cloned());
    out
}

fn is_scope_exec_argv(argv: &[String]) -> bool {
    let [verb, sub, rest @ ..] = argv else {
        return false;
    };
    verb == "scope"
        && sub == "exec"
        && rest
            .iter()
            .position(|a| a == "--")
            .is_some_and(|sep| rest.get(sep + 1).is_some_and(|w| !w.is_empty()))
}

pub struct AfSupervisedSpawn<'a> {
    pub home_dir: &'a Path,
    pub cwd: &'a Path,
    pub argv: &'a [String],
    pub stdout: Stdio,
    pub stderr: Stdio,
    pub publish_credential: Option<&'a PublishCredentialHandle>,
    pub project_ci_env: bool,
}

#[derive(Debug)]
pub struct AfSupervisedChild {
    pub child: tokio::process::Child,
    pub exe: String,
}

pub async fn spawn_af_supervised(
    spawn: AfSupervisedSpawn<'_>,
) -> Result<AfSupervisedChild, AfInvokeError> {
    if !is_scope_exec_argv(spawn.argv) {
        return Err(AfInvokeError {
            code: "af_supervised_argv_invalid",
            message: "spawn_af_supervised only launches `af scope exec ... -- <argv>`".to_string(),
        });
    }
    let isolation_active = spawn.publish_credential.is_some();
    let (af_bin_env, state_root_env) = read_effective_af_env(spawn.home_dir, None)?;
    let AfLaunch {
        exe_path,
        state_root,
    } = resolve_af_launch(
        spawn.home_dir,
        spawn.cwd,
        None,
        af_bin_env.as_deref(),
        state_root_env.as_deref(),
        isolation_active,
    )
    .await?;
    let exe_str = exe_path.display().to_string();
    let mut cmd = Command::new(&exe_path);
    cmd.args(spawn.argv)
        .current_dir(spawn.cwd)
        .stdin(Stdio::null())
        .stdout(spawn.stdout)
        .stderr(spawn.stderr)
        .kill_on_drop(false)
        .env_remove("AF_HUMAN_SURFACE");
    strip_publish_credential_env_with_isolation(&mut cmd, isolation_active);
    if let Some(ref root) = state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", root);
    }
    if spawn.project_ci_env && std::env::var_os("CI").is_none() {
        cmd.env("CI", "true");
    }
    let mut child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: redact_error_message(
            format!("Failed to spawn {exe_str}: {err}"),
            spawn.publish_credential,
        ),
    })?;
    if let Err(err) = append_af_call_audit(
        &AfInvokeOptions {
            home_dir: spawn.home_dir,
            cwd: spawn.cwd,
            argv: spawn.argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: spawn.publish_credential,
        },
        &exe_str,
        None,
        "",
    ) {
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Err(err);
    }
    Ok(AfSupervisedChild {
        child,
        exe: exe_str,
    })
}

fn redact_error_message(
    message: String,
    publish_credential: Option<&PublishCredentialHandle>,
) -> String {
    match publish_credential {
        Some(cred) => cred.redact(&message),
        None => message,
    }
}

fn af_result_response_with_extra(
    out: &AfInvokeResult,
    registration: Option<&Value>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let status = if out.timed_out {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        StatusCode::OK
    };
    let mut payload = json!({
        "code": out.code,
        "stdout": out.stdout,
        "stderr": out.stderr,
        "timedOut": out.timed_out,
    });
    if let Some(reg) = registration
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("registration".to_string(), reg.clone());
    }
    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}

fn parse_stdout_refusal_json(stdout: &str) -> Option<Value> {
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find_map(|line| {
            serde_json::from_str::<Value>(line)
                .ok()
                .filter(|v| v.get("refused").and_then(Value::as_str).is_some())
        })
}

fn extract_stderr_prefixed_refusal(stderr: &str, code: &str) -> Option<Option<String>> {
    let prefix = format!("{code}:");
    stderr.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        let body = trimmed
            .strip_prefix("af:")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        body.strip_prefix(&prefix).map(|rest| {
            let msg = rest.trim();
            if msg.is_empty() {
                None
            } else {
                Some(msg.to_string())
            }
        })
    })
}

fn classify_af_start_refusal(out: &AfInvokeResult) -> Option<(StatusCode, Value)> {
    if out.timed_out || is_secret_start_refusal(out.code, &out.stdout) {
        return None;
    }
    let exit_code = out.code?;
    let stdout_json = parse_stdout_refusal_json(&out.stdout);
    let stdout_code = stdout_json
        .as_ref()
        .and_then(|v| v.get("refused").and_then(Value::as_str));
    let stdout_msg = stdout_json
        .as_ref()
        .and_then(|v| v.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    match exit_code {
        2 => {
            let stderr_match = extract_stderr_prefixed_refusal(&out.stderr, "composition_invalid");
            if stdout_code != Some("composition_invalid") && stderr_match.is_none() {
                return None;
            }
            let message = stdout_msg
                .or_else(|| stderr_match.flatten())
                .unwrap_or_else(|| "Custom composition validation failed".to_string());
            let mut diag = json!({
                "code": "composition_invalid",
                "exitCode": 2,
                "message": message,
            });
            if let Some(errors) = stdout_json
                .as_ref()
                .and_then(|v| v.get("errors"))
                .filter(|e| e.is_array())
                && let Some(obj) = diag.as_object_mut()
            {
                obj.insert("errors".to_string(), errors.clone());
            }
            Some((StatusCode::UNPROCESSABLE_ENTITY, diag))
        }
        78 => {
            for (refusal_code, default_msg) in [
                (
                    "kit_upgrade_blocked",
                    "Project kit upgrade is blocked by active runs",
                ),
                (
                    "kit_too_old",
                    "Project kit version is too old for this workflow",
                ),
            ] {
                let stderr_match = extract_stderr_prefixed_refusal(&out.stderr, refusal_code);
                if stdout_code == Some(refusal_code) || stderr_match.is_some() {
                    let message = stdout_msg
                        .or_else(|| stderr_match.flatten())
                        .unwrap_or_else(|| default_msg.to_string());
                    return Some((
                        StatusCode::CONFLICT,
                        json!({
                            "code": refusal_code,
                            "exitCode": 78,
                            "message": message,
                        }),
                    ));
                }
            }
            None
        }
        _ => None,
    }
}

fn af_start_result_payload(out: &AfInvokeResult) -> (StatusCode, Value) {
    let mut payload = json!({
        "code": out.code,
        "stdout": out.stdout,
        "stderr": out.stderr,
        "timedOut": out.timed_out,
    });
    if let Some((status, diagnostic)) = classify_af_start_refusal(out) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("diagnostic".to_string(), diagnostic);
        }
        return (status, payload);
    }
    let status = if out.timed_out {
        StatusCode::GATEWAY_TIMEOUT
    } else {
        StatusCode::OK
    };
    (status, payload)
}

fn af_start_result_response(
    out: &AfInvokeResult,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    let (status, payload) = af_start_result_payload(out);
    json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}

pub(super) fn af_result_response(
    res: Result<AfInvokeResult, AfInvokeError>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(out) => af_result_response_with_extra(&out, None, ctx),
        Err(err) => json_error_opts(
            StatusCode::BAD_GATEWAY,
            err.code,
            &err.message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn non_empty_trimmed_opt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn project_add_invoke_error_payload(
    err: &AfInvokeError,
    data_dir: &Path,
) -> (StatusCode, Value) {
    let mut diag = json!({
        "code": err.code,
        "reason": err.message,
    });
    if let Some(obj) = diag.as_object_mut() {
        match err.code {
            "tools_lock_missing" | "tools_lock_invalid" | "af_not_executable" => {
                obj.insert(
                    "expectedLockPath".to_string(),
                    Value::String(data_dir.join("tools.lock.json").display().to_string()),
                );
                obj.insert(
                    "remediationCommand".to_string(),
                    Value::String("af tools resolve".to_string()),
                );
                obj.insert(
                    "envVarHint".to_string(),
                    Value::String("AF_BIN".to_string()),
                );
            }
            "state_root_resolution_failed" => {
                obj.insert(
                    "envVarHint".to_string(),
                    Value::String("AGENT_FLOW_STATE_ROOT".to_string()),
                );
            }
            _ => {}
        }
    }
    let payload = json!({
        "error": {
            "code": err.code,
            "message": err.message,
        },
        "diagnostic": diag,
    });
    (StatusCode::BAD_GATEWAY, payload)
}

fn extract_project_add_prefixed_refusal(stderr: &str, code: &str) -> Option<Option<String>> {
    if let Some(found) = extract_stderr_prefixed_refusal(stderr, code) {
        return Some(found);
    }
    let suffix = format!("{code}:");
    stderr.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        let after_af = trimmed
            .strip_prefix("af ")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let (_, after_subcmd) = after_af.split_once(':')?;
        after_subcmd.trim_start().strip_prefix(&suffix).map(|rest| {
            let msg = rest.trim();
            if msg.is_empty() {
                None
            } else {
                Some(msg.to_string())
            }
        })
    })
}

pub(crate) fn classify_project_add_refusal(
    out: &AfInvokeResult,
) -> Option<(StatusCode, &'static str, String, Value)> {
    if out.timed_out {
        return None;
    }
    let exit_code = out.code?;
    if !matches!(exit_code, 2 | 78) {
        return None;
    }
    let stdout_json = parse_stdout_refusal_json(&out.stdout);
    let stdout_code = stdout_json
        .as_ref()
        .and_then(|v| v.get("refused").and_then(Value::as_str));
    let stdout_msg = stdout_json
        .as_ref()
        .and_then(|v| v.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let matched = match stdout_code {
        Some("kit_upgrade_blocked") if exit_code == 78 => Some((
            "kit_upgrade_blocked",
            "Project kit upgrade is blocked by active runs",
            "af status --all",
            None,
            None,
        )),
        Some("state_root_mismatch") => Some((
            "state_root_mismatch",
            "Repository is registered under a different AgentFlow state root",
            "af project add --rebind",
            Some("AGENT_FLOW_STATE_ROOT"),
            None,
        )),
        _ => {
            let mut found = None;
            if exit_code == 78
                && let Some(stderr_msg) =
                    extract_project_add_prefixed_refusal(&out.stderr, "kit_upgrade_blocked")
            {
                found = Some((
                    "kit_upgrade_blocked",
                    "Project kit upgrade is blocked by active runs",
                    "af status --all",
                    None,
                    stderr_msg,
                ));
            }
            if found.is_none()
                && let Some(stderr_msg) =
                    extract_project_add_prefixed_refusal(&out.stderr, "state_root_mismatch")
            {
                found = Some((
                    "state_root_mismatch",
                    "Repository is registered under a different AgentFlow state root",
                    "af project add --rebind",
                    Some("AGENT_FLOW_STATE_ROOT"),
                    stderr_msg,
                ));
            }
            found
        }
    }?;

    let (refusal_code, default_msg, remediation_cmd, env_var_hint, stderr_msg) = matched;
    let message = stdout_msg
        .or(stderr_msg)
        .or_else(|| non_empty_trimmed_opt(&out.stderr))
        .or_else(|| non_empty_trimmed_opt(&out.stdout))
        .unwrap_or_else(|| default_msg.to_string());
    let mut diag = json!({
        "code": refusal_code,
        "exitCode": exit_code,
        "message": message,
        "reason": message,
        "remediationCommand": remediation_cmd,
    });
    if let Some(hint) = env_var_hint
        && let Some(obj) = diag.as_object_mut()
    {
        obj.insert("envVarHint".to_string(), Value::String(hint.to_string()));
    }
    Some((StatusCode::CONFLICT, refusal_code, message, diag))
}

async fn project_add_result_response(
    res: Result<AfInvokeResult, AfInvokeError>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(out) => {
            if !out.timed_out
                && out.code == Some(0)
                && let Some(reg) = parse_project_add_registration(&out.stdout)
            {
                let project = reg["project"].clone();
                if let Err(err) = run_db(ctx.db, move |db| Registry::register(db, &project)).await {
                    return db_error_response(err, &ctx.as_batch1());
                }
                return af_result_response_with_extra(&out, Some(&reg), ctx);
            }
            if let Some((status, err_code, message, diagnostic)) =
                classify_project_add_refusal(&out)
            {
                let payload = json!({
                    "error": {
                        "code": err_code,
                        "message": message,
                    },
                    "diagnostic": diagnostic,
                    "code": out.code,
                    "stdout": out.stdout,
                    "stderr": out.stderr,
                    "timedOut": out.timed_out,
                });
                return json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp);
            }
            af_result_response_with_extra(&out, None, ctx)
        }
        Err(err) => {
            let (status, payload) = project_add_invoke_error_payload(&err, ctx.data_dir);
            json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
        }
    }
}

pub(crate) fn resolve_af_project_cwd(data_dir: &Path, project_id: &str) -> Option<PathBuf> {
    if project_id.is_empty() {
        return None;
    }
    let reader = ProjectionReader::for_data_dir(data_dir);
    let conn = reader.open_readonly()?;
    let path: Option<String> = conn
        .query_row(
            "SELECT path FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .ok();
    path.map(PathBuf::from).filter(|p| p.is_dir())
}

pub(super) fn is_diagnostic_user_input_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "userinput"
            | "user_input"
            | "usermessage"
            | "user_message"
            | "prompt"
            | "rawprompt"
            | "raw_prompt"
            | "rawinput"
            | "raw_input"
    )
}

pub(super) fn sanitize_diagnostic_str(raw: &str, install_token: &str) -> String {
    let scrubbed = if !install_token.is_empty() && raw.contains(install_token) {
        raw.replace(install_token, "[REDACTED]")
    } else {
        raw.to_string()
    };
    redact_sensitive_text_untruncated(&scrubbed)
}

fn sanitize_diagnostic_json(value: &Value, install_token: &str) -> Value {
    match value {
        Value::String(s) => Value::String(sanitize_diagnostic_str(s, install_token)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| sanitize_diagnostic_json(v, install_token))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                if is_sensitive_json_key(k) {
                    out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                } else if is_diagnostic_user_input_key(k) {
                    out.insert(k.clone(), Value::String("[OMITTED_USER_INPUT]".to_string()));
                } else {
                    out.insert(k.clone(), sanitize_diagnostic_json(v, install_token));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

pub(super) fn is_canonical_uuid_str(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(idx, ch)| match idx {
        8 | 13 | 18 | 23 => *ch == b'-',
        _ => ch.is_ascii_hexdigit(),
    })
}

fn parse_canonical_incident_id(raw: &str, install_token: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "[REDACTED]" {
        return None;
    }
    if !install_token.is_empty() && (trimmed == install_token || trimmed.contains(install_token)) {
        return None;
    }
    if is_canonical_uuid_str(trimmed) {
        return Some(trimmed.to_ascii_lowercase());
    }
    if trimmed.len() <= 32
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && !trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && inspect_text_for_persistence(trimmed) == SecretVerdict::Clean
        && sanitize_diagnostic_str(trimmed, install_token) == trimmed
    {
        return Some(trimmed.to_string());
    }
    None
}

fn sanitize_diagnostic_trace_for_output(trace: &Value, install_token: &str) -> Value {
    let Some(map) = trace.as_object() else {
        return sanitize_diagnostic_json(trace, install_token);
    };
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, v) in map {
        if k == "id"
            && let Some(raw_id) = v.as_str()
            && let Some(valid_id) = parse_canonical_incident_id(raw_id, install_token)
        {
            out.insert(k.clone(), Value::String(valid_id));
        } else if is_sensitive_json_key(k) {
            out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
        } else if is_diagnostic_user_input_key(k) {
            out.insert(k.clone(), Value::String("[OMITTED_USER_INPUT]".to_string()));
        } else {
            out.insert(k.clone(), sanitize_diagnostic_json(v, install_token));
        }
    }
    Value::Object(out)
}
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        ScopeExecRole, apply_af_start_worker_pin_for_host, build_af_op_argv,
        build_screen_af_op_argv, is_scope_exec_argv, parse_host_id, role_scope_exec_argv,
        scope_exec_argv, with_host_arg, worker_pin_from_start_body,
    };
    use crate::features::af_cli::grade_d_model_preset::GradeDModelSpec;
    use crate::providers::SupportedProvider;

    fn screen_start_argv(body: serde_json::Value) -> Vec<String> {
        build_screen_af_op_argv("start", &body, &|_: SupportedProvider, _: &str| None)
            .expect("build argv")
            .expect("some argv")
            .0
    }

    #[test]
    fn screen_start_claude_model_becomes_managed_provider_qualified_worker_model() {
        for provider in ["claude", "claude-code"] {
            let argv = screen_start_argv(json!({
                "requestId": "req-1",
                "origin": "card:c1",
                "provider": provider,
                "model": "claude-fable-5-2",
                "task": "t"
            }));
            assert_eq!(
                argv,
                vec![
                    "start",
                    "--request-id",
                    "req-1",
                    "--origin",
                    "card:c1",
                    "--provider",
                    "claude",
                    "--model",
                    "worker=claude:claude-fable-5-2",
                    "--managed",
                    "t"
                ],
                "{provider}"
            );
        }
    }

    #[test]
    fn screen_start_uses_discovered_resolved_id_and_keeps_no_model_start_unmanaged() {
        let resolve = |provider: SupportedProvider, id: &str| {
            (provider == SupportedProvider::Claude && id == "opus")
                .then(|| "claude-opus-5-5".to_string())
        };
        let (argv, _) = build_screen_af_op_argv(
            "start",
            &json!({"provider": "claude", "model": "worker=opus", "effort": "high", "task": "t"}),
            &resolve,
        )
        .expect("build argv")
        .expect("some argv");
        let model_at = argv.iter().position(|a| a == "--model").expect("--model");
        assert_eq!(argv[model_at + 1], "worker=claude:claude-opus-5-5");
        assert!(argv.iter().any(|a| a == "--managed"));
        assert!(argv.windows(2).any(|w| w == ["--effort", "worker=high"]));

        let plain =
            screen_start_argv(json!({"provider": "codex", "model": "default", "task": "t"}));
        assert!(!plain.iter().any(|a| a == "--model" || a == "--managed"));
    }

    #[test]
    fn screen_start_rejects_bad_model_before_provider_checks() {
        for body in [
            json!({"provider": "claude", "model": "reviewer=claude-fable-5-2", "task": "t"}),
            json!({"provider": "claude", "model": "claude:claude-fable-5-2", "task": "t"}),
            json!({"provider": "claude", "model": "opus", "task": "t"}),
            json!({"model": "claude-fable-5-2", "task": "t"}),
            json!({"provider": "nope", "model": "claude-fable-5-2", "task": "t"}),
        ] {
            let err =
                build_screen_af_op_argv("start", &body, &|_: SupportedProvider, _: &str| None)
                    .expect_err("must reject");
            assert_eq!(err.0, "invalid_request", "{body}");
        }
    }

    #[test]
    fn build_af_op_argv_start_passes_flags_and_worker_model_effort() {
        let (argv, needs_project) = build_af_op_argv(
            "start",
            &json!({
                "project": "p1",
                "title": "Fix login",
                "composition": ".agent-flow/compositions/fast.yaml",
                "requestId": "req-42",
                "origin": "card:c1",
                "provider": "claude-code",
                "model": "opus",
                "effort": "high",
                "managed": true,
                "task": "Fix the login flow"
            }),
        )
        .expect("build argv")
        .expect("some argv");

        assert!(needs_project);
        assert_eq!(
            argv,
            vec![
                "start",
                "--request-id",
                "req-42",
                "--origin",
                "card:c1",
                "--title",
                "Fix login",
                "--provider",
                "claude",
                "--composition",
                ".agent-flow/compositions/fast.yaml",
                "--model",
                "worker=opus",
                "--effort",
                "worker=high",
                "--managed",
                "Fix the login flow",
            ]
        );
    }

    #[test]
    fn a_dash_leading_task_is_never_an_af_start_option() {
        for op in ["start", "pm-start"] {
            for task in ["- fix login", "--exec-arg=--dangerously-skip-permissions"] {
                let body = json!({ "requestId": "req-7", "origin": "card:c7", "task": task });
                let (argv, _) = build_af_op_argv(op, &body)
                    .expect("build argv")
                    .expect("some argv");
                assert_eq!(argv.last(), Some(&format!("할 일:\n{task}")));
                assert!(!argv.iter().any(|arg| arg == task));
            }
        }
        let error = super::require_task_text("--no-approval").expect_err("option-shaped task");
        assert_eq!(error.0, "invalid_request");
        super::require_task_text("fix login").expect("plain task");
    }

    #[test]
    fn with_host_arg_places_desk_host_after_origin_and_ignores_body_host() {
        let host = "0190a1b2-c3d4-7e5f-8a9b-000000000042";
        let (argv, _) = build_af_op_argv(
            "start",
            &json!({ "requestId": "req-7", "origin": "card:c7", "task": "t", "host": "client" }),
        )
        .expect("build argv")
        .expect("some argv");
        assert!(!argv.iter().any(|a| a == "--host" || a == "client"));
        assert_eq!(
            with_host_arg(argv, host),
            vec![
                "start",
                "--request-id",
                "req-7",
                "--origin",
                "card:c7",
                "--host",
                host,
                "t"
            ]
        );
    }

    #[test]
    fn build_af_op_argv_start_rejects_client_host_in_argv() {
        for extra in [json!(["--host", "x"]), json!(["--host=x"])] {
            let err = build_af_op_argv("start", &json!({ "task": "t", "argv": extra }))
                .expect_err("client --host must be refused");
            assert_eq!(err.0, "invalid_request");
        }
        assert!(
            build_af_op_argv("start", &json!({ "task": "t", "argv": ["--hostile"] }))
                .expect("other flags pass")
                .is_some()
        );
    }

    #[test]
    fn is_scope_exec_argv_requires_separator_and_worker_argv() {
        let words = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(is_scope_exec_argv(&words(&[
            "scope", "exec", "--run", "r", "--", "w"
        ])));
        assert!(!is_scope_exec_argv(&words(&[
            "scope", "exec", "--run", "r"
        ])));
        assert!(!is_scope_exec_argv(&words(&[
            "scope", "exec", "--run", "r", "--"
        ])));
        assert!(!is_scope_exec_argv(&words(&["start", "--", "w"])));
    }

    #[test]
    fn scope_exec_worker_argv_keeps_run_task_attempt_shape() {
        let argv = scope_exec_argv(
            "r1",
            Some("t1"),
            2,
            std::path::Path::new("/s.json"),
            &["w".to_string()],
        );
        assert_eq!(
            argv,
            [
                "scope",
                "exec",
                "--run",
                "r1",
                "--role",
                "worker",
                "--task",
                "t1",
                "--attempt",
                "2",
                "--status-file",
                "/s.json",
                "--",
                "w"
            ]
        );
        assert!(is_scope_exec_argv(&argv));
    }

    #[test]
    fn scope_exec_role_argv_uses_project_and_no_run_task_attempt() {
        let worker = vec!["/bin/pm".to_string(), "-p".to_string()];
        let pm = role_scope_exec_argv(ScopeExecRole::Pm, "proj-1", None, &worker)
            .expect("pm role scope");
        assert_eq!(
            pm,
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                "proj-1",
                "--",
                "/bin/pm",
                "-p"
            ]
        );
        assert!(is_scope_exec_argv(&pm));
        let orch = role_scope_exec_argv(
            ScopeExecRole::Orchestrator,
            "global",
            Some(std::path::Path::new("/s.json")),
            &worker,
        )
        .expect("orchestrator role scope");
        assert_eq!(
            orch,
            [
                "scope",
                "exec",
                "--role",
                "orchestrator",
                "--project",
                "global",
                "--status-file",
                "/s.json",
                "--",
                "/bin/pm",
                "-p"
            ]
        );
        assert!(is_scope_exec_argv(&orch));
        assert!(role_scope_exec_argv(ScopeExecRole::Worker, "p", None, &worker).is_none());
    }

    #[test]
    fn scope_exec_role_argv_rejects_unsafe_inputs() {
        let ok = vec!["/bin/pm".to_string()];
        let pm = |project: &str, status: Option<&str>, argv: &[String]| {
            role_scope_exec_argv(
                ScopeExecRole::Pm,
                project,
                status.map(std::path::Path::new),
                argv,
            )
        };
        assert!(pm("p", None, &ok).is_some());
        assert!(pm("p", Some("/s.json"), &ok).is_some());
        for project in ["", "  ", "a\nb", "a\0b", "-p", "--x"] {
            assert!(pm(project, None, &ok).is_none(), "{project:?}");
        }
        for status in ["", " ", "/s\n.json", "/s\t.json", "-s.json"] {
            assert!(pm("p", Some(status), &ok).is_none(), "{status:?}");
        }
        assert!(pm("p", None, &[]).is_none());
        for first in ["", "  ", "-c", "--x"] {
            let argv = vec![first.to_string(), "y".to_string()];
            assert!(pm("p", None, &argv).is_none(), "{first:?}");
        }
    }

    #[test]
    fn parse_host_id_accepts_only_canonical_uuid_line() {
        assert_eq!(
            parse_host_id("0190a1b2-c3d4-7e5f-8a9b-0000000000aa\n").as_deref(),
            Some("0190a1b2-c3d4-7e5f-8a9b-0000000000aa")
        );
        assert_eq!(parse_host_id("0190A1B2-C3D4-7E5F-8A9B-0000000000AA"), None);
        assert_eq!(parse_host_id("0190a1b2c3d47e5f8a9b0000000000aa"), None);
        assert_eq!(parse_host_id("{\"error\":\"unsupported\"}"), None);
        assert_eq!(parse_host_id(""), None);
    }

    #[test]
    fn build_af_op_argv_start_rejects_providers_without_af_coding_delegation_or_unknown() {
        let agy_err = build_af_op_argv(
            "start",
            &json!({
                "provider": "agy",
                "task": "delegate work"
            }),
        )
        .expect_err("agy does not support af coding delegation");
        assert_eq!(agy_err.0, "unsupported_af_coding_provider");

        let antigravity_err = build_af_op_argv(
            "start",
            &json!({
                "provider": "antigravity",
                "task": "delegate work"
            }),
        )
        .expect_err("antigravity alias must also fail af coding delegation");
        assert_eq!(antigravity_err.0, "unsupported_af_coding_provider");

        for unsupported in ["gemini", "cursor", "unknown-provider"] {
            let err = build_af_op_argv(
                "start",
                &json!({
                    "provider": unsupported,
                    "task": "delegate work"
                }),
            )
            .expect_err("legacy/unknown provider must fail fast");
            assert_eq!(err.0, "invalid_provider");
        }

        let (codex_argv, _) = build_af_op_argv(
            "start",
            &json!({
                "provider": "codex",
                "task": "delegate work"
            }),
        )
        .expect("codex argv")
        .expect("some argv");
        assert!(codex_argv.windows(2).any(|w| w == ["--provider", "codex"]));
    }

    fn start_argv_for_pin(body: serde_json::Value) -> Vec<String> {
        let (argv, _) = build_af_op_argv("start", &body)
            .expect("build argv")
            .expect("some argv");
        let argv = with_host_arg(argv, "host-1");
        let provider = super::start_provider_from_argv(&argv);
        super::with_exec_args(
            argv,
            super::WorkerAutonomyPreset::from_project_autonomy(Some("full")).exec_args(provider),
        )
    }

    fn pin_spec(provider: &str, model: &str, effort: Option<&str>) -> GradeDModelSpec {
        GradeDModelSpec {
            provider: provider.to_string(),
            model: model.to_string(),
            effort: effort.map(ToString::to_string),
        }
    }

    #[test]
    fn macos_grade_d_pin_appends_after_autonomy_pairs_and_drops_worker_flags() {
        let body = json!({
            "project": "p1", "requestId": REQ, "provider": "claude",
            "model": "claude-opus-4-6", "effort": "high", "task": "do it"
        });
        let base = start_argv_for_pin(body.clone());
        let autonomy_pairs = base.iter().filter(|a| *a == "--exec-arg").count();
        assert!(autonomy_pairs > 0);
        let pin = worker_pin_from_start_body(&body, &base).expect("pin");
        let out = apply_af_start_worker_pin_for_host(base.clone(), Some(&pin), false, false, true)
            .expect("pinned");
        assert!(!out.iter().any(|a| a.starts_with("worker=")));
        let first_pin = out
            .windows(2)
            .position(|w| w == ["--exec-arg", "--model"])
            .expect("model pin pair");
        assert_eq!(
            out.iter().filter(|a| *a == "--exec-arg").count(),
            autonomy_pairs + 4
        );
        assert_eq!(
            &out[first_pin..first_pin + 8],
            [
                "--exec-arg",
                "--model",
                "--exec-arg",
                "claude-opus-4-6",
                "--exec-arg",
                "--effort",
                "--exec-arg",
                "high"
            ]
        );
        assert_eq!(out.last().map(String::as_str), Some("do it"));
        let last_autonomy = out[..first_pin].iter().rposition(|a| a == "--exec-arg");
        assert_eq!(last_autonomy, Some(first_pin - 2));

        let codex_body = json!({
            "project": "p1", "requestId": REQ, "provider": "codex",
            "model": "gpt-5.4", "effort": "xhigh", "task": "do it"
        });
        let codex_base = start_argv_for_pin(codex_body.clone());
        let codex_pin = worker_pin_from_start_body(&codex_body, &codex_base).expect("pin");
        let codex_out =
            apply_af_start_worker_pin_for_host(codex_base, Some(&codex_pin), false, false, true)
                .expect("pinned");
        let at = codex_out
            .windows(2)
            .position(|w| w == ["--exec-arg", "-m"])
            .expect("codex pin");
        assert_eq!(
            &codex_out[at..at + 8],
            [
                "--exec-arg",
                "-m",
                "--exec-arg",
                "gpt-5.4",
                "--exec-arg",
                "-c",
                "--exec-arg",
                "model_reasoning_effort=\"xhigh\""
            ]
        );
        assert_eq!(codex_out.last().map(String::as_str), Some("do it"));
    }

    #[test]
    fn grade_d_pin_is_identity_when_class_b_off_managed_non_macos_or_absent() {
        let body = json!({
            "project": "p1", "requestId": REQ, "provider": "claude",
            "model": "opus", "effort": "high", "task": "t"
        });
        let base = start_argv_for_pin(body);
        let pin = pin_spec("claude", "claude-opus-4-6", Some("high"));
        let off = apply_af_start_worker_pin_for_host(base.clone(), Some(&pin), false, true, true)
            .expect("b_off");
        assert_eq!(off, base);
        let managed =
            apply_af_start_worker_pin_for_host(base.clone(), Some(&pin), true, false, true)
                .expect("managed");
        assert_eq!(managed, base);
        let linux =
            apply_af_start_worker_pin_for_host(base.clone(), Some(&pin), false, false, false)
                .expect("linux");
        assert_eq!(linux, base);
        let none = apply_af_start_worker_pin_for_host(base.clone(), None, false, false, true)
            .expect("no pin");
        assert_eq!(none, base);
    }

    #[test]
    fn grade_d_pin_refuses_agy_and_unsafe_values() {
        let base = vec!["start".to_string(), "t".to_string()];
        let agy = pin_spec("agy", "m", None);
        let err = apply_af_start_worker_pin_for_host(base.clone(), Some(&agy), false, false, true)
            .expect_err("agy refused");
        assert_eq!(err.0, "unsupported_af_coding_provider");
        let agy_off =
            apply_af_start_worker_pin_for_host(base.clone(), Some(&agy), false, true, true)
                .expect_err("agy refused even with class b off");
        assert_eq!(agy_off.0, "unsupported_af_coding_provider");
        let inject = pin_spec("claude", "--model-override", None);
        let err = apply_af_start_worker_pin_for_host(base, Some(&inject), false, false, true)
            .expect_err("flag-shaped model refused");
        assert_eq!(err.0, "invalid_request");
    }

    #[test]
    fn worker_pin_from_start_body_skips_absent_default_and_assignment_models() {
        let argv = vec!["start".to_string()];
        assert!(worker_pin_from_start_body(&json!({"effort": "high"}), &argv).is_none());
        assert!(worker_pin_from_start_body(&json!({"model": "default"}), &argv).is_none());
        assert!(worker_pin_from_start_body(&json!({"model": "reviewer=opus"}), &argv).is_none());
        let pin = worker_pin_from_start_body(&json!({"model": "opus"}), &argv).expect("pin");
        assert_eq!(pin, pin_spec("claude", "opus", None));
    }

    #[test]
    fn worker_pin_from_start_body_strips_the_worker_assignment_prefix() {
        let argv = vec!["start".to_string()];
        let pin = worker_pin_from_start_body(
            &json!({"model": "worker=opus", "effort": "worker=high"}),
            &argv,
        )
        .expect("pin");
        assert_eq!(pin, pin_spec("claude", "opus", Some("high")));
        assert!(worker_pin_from_start_body(&json!({"model": "worker=default"}), &argv).is_none());
        assert!(worker_pin_from_start_body(&json!({"model": "worker="}), &argv).is_none());
        let unprefixed_effort = worker_pin_from_start_body(
            &json!({"model": "worker=opus", "effort": "reviewer=low"}),
            &argv,
        )
        .expect("pin");
        assert_eq!(unprefixed_effort, pin_spec("claude", "opus", None));
    }

    #[test]
    fn pinned_start_argv_never_accepts_request_exec_arg() {
        let err = build_af_op_argv(
            "start",
            &json!({"model": "opus", "task": "t", "argv": ["--exec-arg", "--model"]}),
        )
        .expect_err("request --exec-arg rejected");
        assert_eq!(err.0, "invalid_request");
    }

    const RUN: &str = "019a1b2c-3d4e-7f80-9123-456789abcdef";
    const REQ: &str = "5b3c1d2e-8f9a-4b0c-9d1e-2f3a4b5c6d7e";

    #[test]
    fn build_af_op_argv_abort_family_matches_m1_translation_table() {
        let cases = [
            (
                "abort-run",
                json!({"project": "p1", "run": RUN}),
                vec!["abort", "--run", RUN],
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": REQ}),
                vec!["abort", "--request", REQ],
            ),
            (
                "abort",
                json!({"project": "p1", "requestId": REQ.to_ascii_uppercase(), "reason": "x", "argv": ["--run", RUN]}),
                vec!["abort", "--request", REQ],
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": REQ, "requestId": REQ}),
                vec!["abort", "--request", REQ],
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c-1_x"}),
                vec!["abort", "--origin", "card:c-1_x"],
            ),
            (
                "claim",
                json!({"project": "p1", "card": "c1"}),
                vec!["host", "claim", "--origin", "card:c1"],
            ),
            (
                "close",
                json!({"project": "p1", "run": RUN}),
                vec!["reconcile", "--run", RUN, "--end-workers"],
            ),
        ];
        for (op, body, expected) in cases {
            let (argv, needs_project) = build_af_op_argv(op, &body)
                .expect("build argv")
                .unwrap_or_else(|| panic!("{op} must be a known op"));
            assert!(needs_project, "{op}");
            assert_eq!(argv, expected, "{op} {body}");
        }
    }

    #[test]
    fn build_af_op_argv_abort_family_rejects_missing_invalid_or_ambiguous_targets() {
        let other_req = "6b3c1d2e-8f9a-4b0c-9d1e-2f3a4b5c6d7e";
        let cases = [
            ("abort", json!({"project": "p1"}), "abort_target_required"),
            (
                "abort",
                json!({"project": "p1", "card": ""}),
                "abort_target_required",
            ),
            (
                "abort",
                json!({"project": "p1", "run": RUN}),
                "abort_target_required",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": REQ, "card": "c1"}),
                "abort_target_ambiguous",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": REQ, "requestId": other_req}),
                "abort_target_ambiguous",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c1", "run": RUN}),
                "abort_target_ambiguous",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": REQ, "run": RUN}),
                "abort_target_ambiguous",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": "q1"}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": "--cause"}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "request_id": format!(" {REQ}")}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "card:c1"}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c 1"}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c1\u{0}x"}),
                "invalid_request",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "x".repeat(65)}),
                "invalid_request",
            ),
            ("abort", json!({"request_id": REQ}), "invalid_request"),
            (
                "abort-run",
                json!({"project": "p1"}),
                "abort_target_required",
            ),
            (
                "abort-run",
                json!({"project": "  ", "run": RUN}),
                "invalid_request",
            ),
            (
                "abort-run",
                json!({"project": "p1", "run": "--end-workers"}),
                "invalid_request",
            ),
            (
                "abort-run",
                json!({"project": "p1", "run": REQ}),
                "invalid_request",
            ),
            (
                "abort-run",
                json!({"project": "p1", "run": RUN.to_ascii_uppercase()}),
                "invalid_request",
            ),
            (
                "abort-run",
                json!({"project": "p1", "run": format!("{RUN}\u{0}")}),
                "invalid_request",
            ),
            ("claim", json!({"project": "p1"}), "invalid_request"),
            ("claim", json!({"card": "c1"}), "invalid_request"),
            (
                "close",
                json!({"project": "p1", "run": " "}),
                "invalid_request",
            ),
            (
                "close",
                json!({"project": "p1", "run": "-x"}),
                "invalid_request",
            ),
        ];
        for (op, body, code) in cases {
            let err = build_af_op_argv(op, &body).expect_err("must reject");
            assert_eq!(err.0, code, "{op} {body}");
        }
    }

    #[test]
    fn build_af_op_argv_rejects_non_string_targets_and_treats_null_as_absent() {
        let rejected = [
            ("abort-run", json!({"project": "p1", "run": 7}), "run"),
            ("close", json!({"project": "p1", "run": [RUN]}), "run"),
            ("close", json!({"project": "p1", "run": {"id": RUN}}), "run"),
            ("claim", json!({"project": "p1", "card": true}), "card"),
            ("abort", json!({"project": "p1", "card": 1}), "card"),
            (
                "abort",
                json!({"project": "p1", "request_id": [REQ]}),
                "request_id",
            ),
            (
                "abort",
                json!({"project": "p1", "requestId": {"id": REQ}}),
                "requestId",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c1", "request_id": false}),
                "request_id",
            ),
            (
                "close",
                json!({"project": "p1", "run": RUN, "card": 7}),
                "card",
            ),
            (
                "abort-run",
                json!({"project": "p1", "run": RUN, "card": true}),
                "card",
            ),
            (
                "claim",
                json!({"project": "p1", "card": "c1", "run": 7}),
                "run",
            ),
            (
                "abort",
                json!({"project": "p1", "card": "c1", "run": [RUN]}),
                "run",
            ),
        ];
        for (op, body, key) in rejected {
            let err = build_af_op_argv(op, &body).expect_err("must reject");
            assert_eq!(err.0, "invalid_request", "{op} {body}");
            assert_eq!(err.1, format!("Invalid {key}"), "{op} {body}");
        }

        let (argv, _) = build_af_op_argv(
            "abort",
            &json!({"project": "p1", "card": "c1", "run": null, "request_id": null}),
        )
        .expect("null targets are absent")
        .expect("some argv");
        assert_eq!(argv, vec!["abort", "--origin", "card:c1"]);
    }

    fn with_byte(s: &str, index: usize, byte: u8) -> String {
        let mut bytes = s.as_bytes().to_vec();
        bytes[index] = byte;
        String::from_utf8(bytes).expect("ascii")
    }

    fn swap_bytes(s: &str, a: usize, b: usize) -> String {
        let mut bytes = s.as_bytes().to_vec();
        bytes.swap(a, b);
        String::from_utf8(bytes).expect("ascii")
    }

    #[test]
    fn is_uuidv7_requires_the_rfc_variant_nibble() {
        for variant in [b'8', b'9', b'a', b'b'] {
            assert!(super::is_uuidv7(&with_byte(RUN, 19, variant)));
        }
        for variant in [b'0', b'7', b'c', b'f', b'A'] {
            let run = with_byte(RUN, 19, variant);
            assert!(!super::is_uuidv7(&run), "{run}");
            let err = build_af_op_argv("abort-run", &json!({"project": "p1", "run": run}))
                .expect_err("must reject");
            assert_eq!(err.0, "invalid_request");
        }
    }

    #[test]
    fn uuid_checks_reject_misplaced_hyphens() {
        for (a, b) in [
            (7, 8),
            (8, 9),
            (12, 13),
            (13, 14),
            (18, 19),
            (22, 23),
            (23, 24),
        ] {
            let run = swap_bytes(RUN, a, b);
            assert!(!super::is_uuidv7(&run), "{run}");
            let req = swap_bytes(REQ, a, b);
            assert!(!super::is_canonical_uuid(&req), "{req}");
        }
        let no_hyphens = RUN.replace('-', "0");
        assert!(!super::is_uuidv7(&no_hyphens));
        assert!(!super::is_canonical_uuid(&REQ.replace('-', "0")));
        assert!(super::is_uuidv7(RUN));
        assert!(super::is_canonical_uuid(REQ));
    }

    #[test]
    fn build_af_op_argv_start_ignores_client_exec_args_and_rejects_exec_arg_in_argv() {
        let (baseline, _) = build_af_op_argv(
            "start",
            &json!({
                "project": "p1",
                "requestId": REQ,
                "card": "c1",
                "task": "hello"
            }),
        )
        .expect("baseline start")
        .expect("some argv");
        let (with_client_exec, _) = build_af_op_argv(
            "start",
            &json!({
                "project": "p1",
                "requestId": REQ,
                "card": "c1",
                "task": "hello",
                "execArgs": ["--dangerously-skip-permissions"],
                "exec_args": ["--permission-mode", "bypassPermissions"],
                "preset": "full",
                "autonomy": "full",
                "autonomyLevel": 3,
                "approvalMode": "do_not_ask"
            }),
        )
        .expect("start with ignored client execArgs")
        .expect("some argv");
        assert_eq!(with_client_exec, baseline);
        assert!(!with_client_exec.iter().any(|a| a == "--exec-arg"));
        assert!(
            !with_client_exec
                .iter()
                .any(|a| a == "--dangerously-skip-permissions")
        );

        for extra in [
            json!(["--exec-arg", "--dangerously-skip-permissions"]),
            json!(["--exec-arg=--dangerously-skip-permissions"]),
        ] {
            let err = build_af_op_argv("start", &json!({ "task": "t", "argv": extra }))
                .expect_err("client --exec-arg in argv must be rejected");
            assert_eq!(err.0, "invalid_request");
        }
    }

    #[test]
    fn worker_autonomy_preset_closed_table_resolves_per_provider_and_inserts_before_task() {
        use super::{WorkerAutonomyPreset, start_provider_from_argv, with_exec_args};
        use crate::providers::SupportedProvider;
        use af_desk_db::bot_policy::AutonomyLevel;

        assert_eq!(
            WorkerAutonomyPreset::from_bot_autonomy_level(AutonomyLevel::L0),
            WorkerAutonomyPreset::Interactive
        );
        assert_eq!(
            WorkerAutonomyPreset::from_bot_autonomy_level(AutonomyLevel::L1),
            WorkerAutonomyPreset::Interactive
        );
        assert_eq!(
            WorkerAutonomyPreset::from_bot_autonomy_level(AutonomyLevel::L2),
            WorkerAutonomyPreset::WorkspaceAuto
        );
        assert_eq!(
            WorkerAutonomyPreset::from_bot_autonomy_level(AutonomyLevel::L3),
            WorkerAutonomyPreset::WorkspaceAuto
        );

        assert_eq!(
            WorkerAutonomyPreset::from_project_autonomy(None),
            WorkerAutonomyPreset::Interactive
        );
        assert_eq!(
            WorkerAutonomyPreset::from_project_autonomy(Some("read_only")),
            WorkerAutonomyPreset::Interactive
        );
        assert_eq!(
            WorkerAutonomyPreset::from_project_autonomy(Some("supervised")),
            WorkerAutonomyPreset::Interactive
        );
        assert_eq!(
            WorkerAutonomyPreset::from_project_autonomy(Some("auto")),
            WorkerAutonomyPreset::WorkspaceAuto
        );
        assert_eq!(
            WorkerAutonomyPreset::from_project_autonomy(Some("full")),
            WorkerAutonomyPreset::FullBypass
        );

        assert!(
            WorkerAutonomyPreset::Interactive
                .exec_args(SupportedProvider::Claude)
                .is_empty()
        );
        assert!(
            WorkerAutonomyPreset::Interactive
                .exec_args(SupportedProvider::Codex)
                .is_empty()
        );
        assert_eq!(
            WorkerAutonomyPreset::WorkspaceAuto.exec_args(SupportedProvider::Claude),
            &["--permission-mode", "auto"]
        );
        assert_eq!(
            WorkerAutonomyPreset::WorkspaceAuto.exec_args(SupportedProvider::Codex),
            &[
                "-c",
                "sandbox_mode=\"workspace-write\"",
                "-c",
                "approval_policy=\"never\""
            ]
        );
        assert_eq!(
            WorkerAutonomyPreset::FullBypass.exec_args(SupportedProvider::Claude),
            &["--dangerously-skip-permissions"]
        );
        assert_eq!(
            WorkerAutonomyPreset::FullBypass.exec_args(SupportedProvider::Codex),
            &["--dangerously-bypass-approvals-and-sandbox"]
        );
        assert!(
            WorkerAutonomyPreset::WorkspaceAuto
                .exec_args(SupportedProvider::Agy)
                .is_empty()
        );

        let (base, _) = build_af_op_argv(
            "start",
            &json!({ "project": "p1", "requestId": REQ, "card": "c1", "provider": "codex", "task": "ship" }),
        )
        .expect("start")
        .expect("some");
        assert_eq!(start_provider_from_argv(&base), SupportedProvider::Codex);
        let with_host = with_host_arg(base, "0190a1b2-c3d4-7e5f-8a9b-00000000f00d");
        let resolved = with_exec_args(
            with_host,
            WorkerAutonomyPreset::WorkspaceAuto.exec_args(SupportedProvider::Codex),
        );
        assert_eq!(resolved.last().map(String::as_str), Some("ship"));
        assert!(resolved.windows(4).any(|w| w
            == [
                "--exec-arg",
                "-c",
                "--exec-arg",
                "sandbox_mode=\"workspace-write\""
            ]));
        assert!(resolved.windows(4).any(|w| w
            == [
                "--exec-arg",
                "-c",
                "--exec-arg",
                "approval_policy=\"never\""
            ]));
    }

    #[tokio::test]
    async fn resolve_locked_provider_probes_state_root_when_af_bin_is_set() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!(
            "af-cli-lock-probe-{}",
            af_desk_db::write::new_uuid()
        ));
        let home_dir = root.join("home");
        let state_root = root.join("state");
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&home_dir).expect("create home");
        std::fs::create_dir_all(&state_root).expect("create state");
        std::fs::create_dir_all(&bin_dir).expect("create bin");

        let af_bin = bin_dir.join("af");
        let claude_bin = bin_dir.join("claude");
        std::fs::write(
            &af_bin,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then printf '{{\"resolved\":\"{}\"}}\\n'; exit 0; fi\nexit 1\n",
                state_root.display()
            ),
        )
        .expect("write fake af");
        std::fs::write(&claude_bin, "#!/bin/sh\nexit 0\n").expect("write fake claude");
        std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod af");
        std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod claude");

        std::fs::write(
            state_root.join("tools.lock.json"),
            json!({
                "schema": 1,
                "af": { "path": af_bin.display().to_string() },
                "providers": {
                    "claude": { "path": claude_bin.display().to_string() }
                }
            })
            .to_string(),
        )
        .expect("write state_root tools.lock.json");

        let af_bin_str = af_bin.display().to_string();
        let resolved = super::resolve_locked_provider_executable_with_env(
            &home_dir,
            &root,
            None,
            Some(&af_bin_str),
            None,
            None,
            crate::providers::SupportedProvider::Claude,
        )
        .await
        .expect("resolve locked provider via probed state root");
        assert_eq!(resolved, claude_bin);

        let failing_af = bin_dir.join("af-failing");
        std::fs::write(&failing_af, "#!/bin/sh\nexit 1\n").expect("write failing af");
        std::fs::set_permissions(&failing_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod failing af");
        std::fs::write(
            home_dir.join("tools.lock.json"),
            json!({
                "schema": 1,
                "af": { "path": failing_af.display().to_string() },
                "providers": {
                    "claude": { "path": claude_bin.display().to_string() }
                }
            })
            .to_string(),
        )
        .expect("write home tools.lock.json for failing state-root");
        let probe_err = super::resolve_locked_provider_executable_with_env(
            &home_dir,
            &root,
            None,
            None,
            None,
            None,
            crate::providers::SupportedProvider::Claude,
        )
        .await
        .expect_err("state_root_resolution_failed must not fall back to home lockfile");
        assert_eq!(probe_err.code, "state_root_resolution_failed");

        std::fs::write(
            home_dir.join("tools.lock.json"),
            json!({
                "schema": 1,
                "af": { "path": af_bin.display().to_string() },
                "providers": {
                    "claude": { "path": claude_bin.display().to_string() }
                }
            })
            .to_string(),
        )
        .expect("write home tools.lock.json for lock mismatch");
        let failing_af_str = failing_af.display().to_string();
        let mismatch_err = super::resolve_locked_provider_executable_with_env(
            &home_dir,
            &root,
            None,
            Some(&failing_af_str),
            None,
            None,
            crate::providers::SupportedProvider::Claude,
        )
        .await
        .expect_err("tools_lock_invalid must not fall back to home lockfile");
        assert_eq!(mismatch_err.code, "tools_lock_invalid");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn classify_af_start_refusal_maps_structured_contract_and_preserves_other_failures() {
        let make = |code: Option<i32>, stdout: &str, stderr: &str, timed_out: bool| {
            super::AfInvokeResult {
                code,
                stdout: stdout.to_string(),
                stderr: stderr.to_string(),
                timed_out,
                exe: "/usr/local/bin/af".to_string(),
            }
        };

        let (comp_status, comp_body) = super::af_start_result_payload(&make(
            Some(2),
            r#"{"refused":"composition_invalid","message":"graph invalid","errors":[{"code":"V14","path":"nodes.work.rounds_max","message":"rounds_max 11 is outside 1..10"}]}"#,
            "af: composition_invalid: graph invalid\n",
            false,
        ));
        assert_eq!(comp_status, http::StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(comp_body["code"], 2);
        assert_eq!(comp_body["timedOut"], false);
        assert_eq!(
            comp_body["stderr"],
            "af: composition_invalid: graph invalid\n"
        );
        let comp_diag = &comp_body["diagnostic"];
        assert_eq!(comp_diag["code"], "composition_invalid");
        assert_eq!(comp_diag["exitCode"], 2);
        assert_eq!(comp_diag["message"], "graph invalid");
        assert_eq!(comp_diag["errors"][0]["code"], "V14");

        let (old_status, old_body) = super::af_start_result_payload(&make(
            Some(78),
            r#"{"refused":"kit_too_old","message":"custom flow requires afdesk/5"}"#,
            "af: kit_too_old: custom flow requires afdesk/5\n",
            false,
        ));
        assert_eq!(old_status, http::StatusCode::CONFLICT);
        assert_eq!(old_body["code"], 78);
        let old_diag = &old_body["diagnostic"];
        assert_eq!(old_diag["code"], "kit_too_old");
        assert_eq!(old_diag["exitCode"], 78);
        assert_eq!(old_diag["message"], "custom flow requires afdesk/5");

        let (blocked_status, blocked_body) = super::af_start_result_payload(&make(
            Some(78),
            "",
            "af: kit_upgrade_blocked: project has 1 unfinished run(s) running an older kit (run-1)\n",
            false,
        ));
        assert_eq!(blocked_status, http::StatusCode::CONFLICT);
        assert_eq!(blocked_body["code"], 78);
        assert_eq!(blocked_body["stdout"], "");
        assert_eq!(
            blocked_body["stderr"],
            "af: kit_upgrade_blocked: project has 1 unfinished run(s) running an older kit (run-1)\n"
        );
        let blocked_diag = &blocked_body["diagnostic"];
        assert_eq!(blocked_diag["code"], "kit_upgrade_blocked");
        assert_eq!(blocked_diag["exitCode"], 78);
        assert_eq!(
            blocked_diag["message"],
            "project has 1 unfinished run(s) running an older kit (run-1)"
        );

        let (secret_status, secret_body) = super::af_start_result_payload(&make(
            Some(2),
            r#"{"refused":"secret_shaped","message":"secret detected"}"#,
            "af: composition_invalid: spoofed\n",
            false,
        ));
        assert_eq!(secret_status, http::StatusCode::OK);
        assert!(secret_body.get("diagnostic").is_none());

        let (missing_spec_status, missing_spec_body) = super::af_start_result_payload(&make(
            Some(2),
            r#"{"refused":"missing_spec","message":"spec missing"}"#,
            "af: start: spec missing\n",
            false,
        ));
        assert_eq!(missing_spec_status, http::StatusCode::OK);
        assert!(missing_spec_body.get("diagnostic").is_none());

        let (keeper_status, keeper_body) =
            super::af_start_result_payload(&make(Some(78), "", "af: keeper is not ready\n", false));
        assert_eq!(keeper_status, http::StatusCode::OK);
        assert!(keeper_body.get("diagnostic").is_none());

        let (ok_status, ok_body) = super::af_start_result_payload(&make(
            Some(0),
            r#"{"refused":"kit_upgrade_blocked"}"#,
            "af: kit_upgrade_blocked: ignored\n",
            false,
        ));
        assert_eq!(ok_status, http::StatusCode::OK);
        assert!(ok_body.get("diagnostic").is_none());

        let (timeout_status, timeout_body) = super::af_start_result_payload(&make(
            None,
            "",
            "af: kit_upgrade_blocked: timed out\n",
            true,
        ));
        assert_eq!(timeout_status, http::StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(timeout_body["timedOut"], true);
        assert!(timeout_body.get("diagnostic").is_none());
    }

    #[test]
    fn incidents_store_preserves_summary_prior_fields_and_projects_incidents_across_all_actions() {
        let dir = std::env::temp_dir().join(format!(
            "af-cli-incidents-test-{}-{}",
            std::process::id(),
            super::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let owner = "desktop_owner:local";
        let mode = crate::config::HostMode::Normal;

        let (_, report_payload) = crate::features::af_cli::incidents::execute_incident_action(
            &dir,
            owner,
            mode,
            "report",
            &json!({
                "summary": "Worker stall during merge",
                "title": "Merge stall",
                "projectId": "p1",
                "severity": "high"
            }),
        )
        .expect("report incident");
        let id = report_payload["id"]
            .as_str()
            .expect("incident id")
            .to_string();
        assert_eq!(report_payload["record"]["action"], "report");
        assert_eq!(
            report_payload["record"]["data"]["summary"],
            "Worker stall during merge"
        );

        let blocked_publish = crate::features::af_cli::incidents::execute_incident_action(
            &dir,
            owner,
            mode,
            "publish",
            &json!({ "id": id }),
        )
        .expect_err("unconfigured unapproved publish must be blocked");
        assert_eq!(blocked_publish.code, "publish_disabled");

        let pre_publish_actions = [
            ("forward-diagnostic", json!({ "id": id, "projectId": "p1" })),
            (
                "reassign",
                json!({ "id": id, "draftId": id, "ownerRepo": "desk", "target": "desk/repo#77", "summary": "" }),
            ),
            ("merge", json!({ "id": id, "mergedWith": "inc-old" })),
            (
                "split",
                json!({ "id": id, "splitReason": "separate root cause" }),
            ),
            ("link", json!({ "id": id, "linkedIssue": "desk/repo#77" })),
            (
                "publish-config",
                json!({
                    "id": id,
                    "targetRepo": "chonamdoo/agentflow-desk",
                    "writerId": "desk-local-writer",
                    "enable": true,
                    "summary": null
                }),
            ),
            (
                "approve",
                json!({
                    "id": id,
                    "draftId": id,
                    "targetRepo": "chonamdoo/agentflow-desk",
                    "action": "update",
                    "issueNumber": 77
                }),
            ),
        ];

        let mut approval_id = String::new();
        for (step, (action, body)) in pre_publish_actions.iter().enumerate() {
            let (_, payload) = crate::features::af_cli::incidents::execute_incident_action(
                &dir, owner, mode, action, body,
            )
            .unwrap_or_else(|err| panic!("{action} failed: {err:?}"));
            assert_eq!(payload["id"], id, "{action}");
            let rec = &payload["record"];
            assert_eq!(rec["action"], *action, "{action}");
            assert_eq!(
                rec["data"]["summary"], "Worker stall during merge",
                "{action} wiped summary"
            );
            assert_eq!(rec["data"]["title"], "Merge stall", "{action} wiped title");
            assert_eq!(
                rec["data"]["severity"], "high",
                "{action} wiped prior severity"
            );
            if step >= 1 {
                assert_eq!(
                    rec["data"]["target"], "desk/repo#77",
                    "{action} wiped prior target"
                );
            }
            if *action == "approve" {
                approval_id = payload["approvalId"]
                    .as_str()
                    .expect("approvalId")
                    .to_string();
            }
        }

        let err = crate::features::af_cli::incidents::execute_incident_action(
            &dir,
            owner,
            mode,
            "publish",
            &json!({
                "id": id, "draftId": id, "targetRepo": "chonamdoo/agentflow-desk",
                "action": "update", "issueNumber": 77, "approvalId": approval_id,
                "publishedUrl": "https://example.invalid/77"
            }),
        )
        .unwrap_err();
        assert_eq!(err.code, "publish_unsupported");
        assert_eq!(err.extra.unwrap()["external_requests_sent"], 0);

        let post_approval_actions = [
            (
                "evaluate-reopen",
                json!({ "id": id, "binaryVersion": "0.2.0", "provenanceVerified": true, "binaryFixIncluded": false }),
            ),
            ("tracking", json!({ "id": id, "assigned": true })),
        ];

        for (offset, (action, body)) in post_approval_actions.iter().enumerate() {
            let (_, payload) = crate::features::af_cli::incidents::execute_incident_action(
                &dir, owner, mode, action, body,
            )
            .unwrap_or_else(|err| panic!("{action} failed: {err:?}"));
            let rec = &payload["record"];
            assert_eq!(rec["action"], *action, "{action}");
            assert_eq!(
                rec["data"]["summary"], "Worker stall during merge",
                "{action} wiped summary"
            );
            assert_eq!(
                rec["history"].as_array().map(Vec::len),
                Some(pre_publish_actions.len() + offset + 2),
                "{action} history length"
            );
        }

        let store = crate::features::af_cli::incidents::read_incidents_store(&dir);
        let draft = &store["drafts"][&id];
        assert_eq!(draft["action"], "tracking");
        assert_eq!(draft["data"]["summary"], "Worker stall during merge");
        assert_eq!(draft["data"]["target"], "desk/repo#77");
        let incidents = store["incidents"].as_array().expect("incidents array");
        assert_eq!(incidents.len(), 2);
        let main_inc = incidents
            .iter()
            .find(|item| item["id"] == id)
            .expect("main incident in list");
        assert_eq!(main_inc["action"], "tracking");
        assert_eq!(main_inc["data"]["summary"], "Worker stall during merge");
        assert!(store["drafts"].get(format!("{id}-split")).is_some());

        let tracking_raw =
            std::fs::read_to_string(dir.join("af-incidents-tracking.json")).expect("read tracking");
        let tracking: serde_json::Value =
            serde_json::from_str(&tracking_raw).expect("parse tracking");
        assert_eq!(
            tracking[&id]["data"]["summary"],
            "Worker stall during merge"
        );

        std::fs::write(
            dir.join("af-incidents.json"),
            serde_json::to_vec(&json!({
                "incidents": [],
                "drafts": {
                    "legacy-1": {
                        "id": "legacy-1",
                        "action": "report",
                        "updatedAt": "2026-12-01T00:00:00Z",
                        "data": { "summary": "Legacy draft only" }
                    }
                }
            }))
            .expect("serialize legacy store"),
        )
        .expect("write legacy store");
        let legacy_store = crate::features::af_cli::incidents::read_incidents_store(&dir);
        let legacy_incidents = legacy_store["incidents"]
            .as_array()
            .expect("legacy incidents projected");
        assert_eq!(legacy_incidents.len(), 1);
        assert_eq!(legacy_incidents[0]["id"], "legacy-1");
        assert_eq!(legacy_incidents[0]["data"]["summary"], "Legacy draft only");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incidents_store_separates_distinct_uuid_incidents_without_redacted_key_collision() {
        let dir = std::env::temp_dir().join(format!(
            "af-cli-incidents-sep-{}-{}",
            std::process::id(),
            super::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let owner = "desktop_owner:test";
        let mode = crate::config::HostMode::Normal;
        let run_action = |action: &str, body: &serde_json::Value, tok: &str| {
            let (_, payload) =
                crate::features::af_cli::incidents::execute_incident_action_with_token(
                    &dir, owner, mode, action, body, tok,
                )
                .unwrap_or_else(|err| panic!("{action} failed: {err:?}"));
            (
                payload["id"].as_str().expect("id").to_string(),
                payload["record"].clone(),
            )
        };

        let (id_a, _) = run_action(
            "report",
            &json!({ "summary": "Incident Alpha summary", "title": "Alpha" }),
            "install-secret-token-xyz",
        );
        let (id_b, _) = run_action(
            "report",
            &json!({ "summary": "Incident Beta summary", "title": "Beta" }),
            "install-secret-token-xyz",
        );
        assert_ne!(id_a, id_b);
        assert_ne!(id_a, "[REDACTED]");
        assert_ne!(id_b, "[REDACTED]");

        let (ret_a, rec_a) = run_action(
            "forward-diagnostic",
            &json!({ "id": id_a, "projectId": "proj-a" }),
            "install-secret-token-xyz",
        );
        let (ret_b, rec_b) = run_action(
            "reassign",
            &json!({ "id": id_b, "draftId": id_b, "ownerRepo": "desk", "target": "desk/repo#99" }),
            "install-secret-token-xyz",
        );
        assert_eq!(ret_a, id_a);
        assert_eq!(ret_b, id_b);
        assert_eq!(rec_a["data"]["summary"], "Incident Alpha summary");
        assert_eq!(rec_b["data"]["summary"], "Incident Beta summary");
        assert_eq!(rec_b["data"]["target"], "desk/repo#99");
        assert!(rec_a["data"].get("target").is_none());

        let (ret_a_draft_unshadowed, rec_a_draft_unshadowed) = run_action(
            "approve",
            &json!({ "id": "[REDACTED]", "draftId": id_a }),
            "install-secret-token-xyz",
        );
        assert_eq!(ret_a_draft_unshadowed, id_a);
        assert_eq!(rec_a_draft_unshadowed["id"], id_a);
        assert_eq!(rec_a_draft_unshadowed["data"]["draftId"], id_a);
        assert_eq!(
            rec_a_draft_unshadowed["data"]["summary"],
            "Incident Alpha summary"
        );

        let secret_shadow = format!("{}{}", "sk-ant-api03-", "shadow_secret_9876543210123456");
        let (ret_b_incident_id, rec_b_incident_id) = run_action(
            "tracking",
            &json!({ "id": secret_shadow, "incidentId": id_b, "assigned": true }),
            "install-secret-token-xyz",
        );
        assert_eq!(ret_b_incident_id, id_b);
        assert_eq!(rec_b_incident_id["id"], id_b);
        assert_eq!(rec_b_incident_id["data"]["incidentId"], id_b);
        assert_eq!(rec_b_incident_id["data"]["id"], "[REDACTED]");
        assert!(
            !serde_json::to_string(&rec_b_incident_id)
                .expect("serialize")
                .contains(&secret_shadow)
        );

        let store = crate::features::af_cli::incidents::read_incidents_store(&dir);
        let drafts = store["drafts"].as_object().expect("drafts map");
        assert_eq!(drafts.len(), 2);
        assert!(drafts.get("[REDACTED]").is_none());
        assert_eq!(drafts[&id_a]["id"], id_a);
        assert_eq!(drafts[&id_a]["data"]["draftId"], id_a);
        assert_eq!(drafts[&id_b]["id"], id_b);
        assert_eq!(drafts[&id_b]["data"]["incidentId"], id_b);
        let incidents = store["incidents"].as_array().expect("incidents list");
        assert_eq!(incidents.len(), 2);
        assert!(incidents.iter().any(|item| item["id"] == id_a));
        assert!(incidents.iter().any(|item| item["id"] == id_b));

        let trace_id_a = super::new_uuid();
        let trace_id_b = super::new_uuid();
        assert_ne!(trace_id_a, trace_id_b);
        let trace_a = super::sanitize_diagnostic_trace_for_output(
            &json!({
                "id": trace_id_a,
                "ts": "2026-12-13T19:00:00Z",
                "payload": {
                    "nested": {
                        "id": format!("{}{}", "sk-ant-api03-", "nested_secret_value_1234567890"),
                        "userInput": "PRIVATE_NESTED_PROMPT"
                    }
                }
            }),
            "install-secret-token-xyz",
        );
        let trace_b = super::sanitize_diagnostic_trace_for_output(
            &json!({
                "id": trace_id_b,
                "ts": "2026-12-13T19:00:01Z",
                "payload": { "incidentId": id_b }
            }),
            "install-secret-token-xyz",
        );
        assert_eq!(trace_a["id"], trace_id_a);
        assert_eq!(trace_b["id"], trace_id_b);
        assert_ne!(trace_a["id"], trace_b["id"]);
        let trace_text = serde_json::to_string(&trace_a).expect("serialize trace");
        assert!(!trace_text.contains("nested_secret_value_1234567890"));
        assert!(!trace_text.contains("PRIVATE_NESTED_PROMPT"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incidents_and_diagnostics_redact_token_shaped_ids_nested_ids_and_user_input() {
        let dir = std::env::temp_dir().join(format!(
            "af-cli-incidents-redact-{}-{}",
            std::process::id(),
            super::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let install_tok = "99999999-8888-4777-8666-555555555555";
        let anthropic_tok = format!("{}{}", "sk-ant-api03-", "secret_cli_token_0987654321");
        let github_tok = format!("{}{}", "ghp_", "abcdef0123456789abcdef0123456789abcd");
        let bearer_tok = format!("Authorization: Bearer {anthropic_tok}");
        let hex_secret = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4";
        let b64_secret = "dG9rZW4tc2VjcmV0LXZhbHVlLTIwMjYtMTItMTM=";
        let user_prose = "please fix my secret account password right now";

        for bad_id in [
            install_tok,
            anthropic_tok.as_str(),
            github_tok.as_str(),
            bearer_tok.as_str(),
            hex_secret,
            b64_secret,
            user_prose,
            "[REDACTED]",
        ] {
            let (_, payload) =
                crate::features::af_cli::incidents::execute_incident_action_with_token(
                    &dir,
                    "desktop_owner:test",
                    crate::config::HostMode::Normal,
                    "report",
                    &json!({
                        "id": bad_id,
                        "draftId": bad_id,
                        "summary": format!("diag with {github_tok} and {bearer_tok}"),
                        "userInput": user_prose,
                        "nested": {
                            "id": anthropic_tok,
                            "tokenId": github_tok,
                            "nestedHex": { "id": hex_secret },
                            "nestedB64": { "id": b64_secret },
                            "nestedUser": { "id": user_prose },
                            "installRef": install_tok
                        }
                    }),
                    install_tok,
                )
                .expect("report succeeds with safe generated id");
            let assigned_id = payload["id"].as_str().expect("id").to_string();
            let rec = payload["record"].clone();
            assert_ne!(
                assigned_id, bad_id,
                "secret/prose must not become record id"
            );
            assert_ne!(assigned_id, "[REDACTED]");
            assert!(super::is_canonical_uuid_str(&assigned_id));
            let rec_text = serde_json::to_string(&rec).expect("serialize rec");
            assert!(!rec_text.contains(install_tok));
            assert!(!rec_text.contains(&anthropic_tok));
            assert!(!rec_text.contains(&github_tok));
            assert!(!rec_text.contains(hex_secret));
            assert!(!rec_text.contains(b64_secret));
            assert!(!rec_text.contains(user_prose));
        }

        let disk_raw =
            std::fs::read_to_string(dir.join("af-incidents.json")).expect("read disk store");
        assert!(!disk_raw.contains(install_tok));
        assert!(!disk_raw.contains(&anthropic_tok));
        assert!(!disk_raw.contains(&github_tok));
        assert!(!disk_raw.contains(hex_secret));
        assert!(!disk_raw.contains(b64_secret));
        assert!(!disk_raw.contains(user_prose));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_add_diagnostic_payload_and_refusal_classification_match_contract() {
        let data_dir = std::path::Path::new("/tmp/af-desk-data");
        let missing = super::AfInvokeError {
            code: "tools_lock_missing",
            message:
                "Missing tools.lock.json at /tmp/af-desk-data/tools.lock.json and AF_BIN is not set"
                    .to_string(),
        };
        let (status, payload) = super::project_add_invoke_error_payload(&missing, data_dir);
        assert_eq!(status, http::StatusCode::BAD_GATEWAY);
        assert_eq!(payload["error"]["code"], "tools_lock_missing");
        assert_eq!(payload["diagnostic"]["code"], "tools_lock_missing");
        assert_eq!(
            payload["diagnostic"]["expectedLockPath"],
            "/tmp/af-desk-data/tools.lock.json"
        );
        assert_eq!(
            payload["diagnostic"]["remediationCommand"],
            "af tools resolve"
        );
        assert_eq!(payload["diagnostic"]["envVarHint"], "AF_BIN");

        let blocked = super::AfInvokeResult {
            code: Some(78),
            stdout: String::new(),
            stderr: "af: kit_upgrade_blocked: active run run-1 exists\n".to_string(),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        let (b_status, b_code, b_msg, b_diag) =
            super::classify_project_add_refusal(&blocked).expect("kit_upgrade_blocked");
        assert_eq!(b_status, http::StatusCode::CONFLICT);
        assert_eq!(b_code, "kit_upgrade_blocked");
        assert_eq!(b_msg, "active run run-1 exists");
        assert_eq!(b_diag["code"], "kit_upgrade_blocked");
        assert_eq!(b_diag["exitCode"], 78);

        let mismatch = super::AfInvokeResult {
            code: Some(2),
            stdout: r#"{"refused":"state_root_mismatch","message":"state root differs"}"#
                .to_string(),
            stderr: String::new(),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        let (m_status, m_code, m_msg, m_diag) =
            super::classify_project_add_refusal(&mismatch).expect("state_root_mismatch");
        assert_eq!(m_status, http::StatusCode::CONFLICT);
        assert_eq!(m_code, "state_root_mismatch");
        assert_eq!(m_msg, "state root differs");
        assert_eq!(m_diag["code"], "state_root_mismatch");
        assert_eq!(m_diag["exitCode"], 2);

        let v1 = super::AfInvokeResult {
            code: Some(2),
            stdout: String::new(),
            stderr: "af: v1 registrations are present\n".to_string(),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        assert!(super::classify_project_add_refusal(&v1).is_none());

        let v1_with_keyword_path = super::AfInvokeResult {
            code: Some(2),
            stdout: String::new(),
            stderr: [
                "af install: v1 registration: /Users/dev/kit_upgrade_blocked/.claude/settings.json Stop: '/Users/dev/state_root_mismatch/.agent-flow/bin/agent-flow-hook'",
                "af: v1 registrations are present — nothing was written",
            ]
            .join("\n"),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        assert!(super::classify_project_add_refusal(&v1_with_keyword_path).is_none());

        let blocked_exit2 = super::AfInvokeResult {
            code: Some(2),
            stdout: String::new(),
            stderr: "af: kit_upgrade_blocked: wrong exit code\n".to_string(),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        assert!(super::classify_project_add_refusal(&blocked_exit2).is_none());

        let structured_wins = super::AfInvokeResult {
            code: Some(78),
            stdout: r#"{"refused":"state_root_mismatch","message":"state root differs"}"#
                .to_string(),
            stderr: "af: kit_upgrade_blocked: secondary mention\n".to_string(),
            timed_out: false,
            exe: "/usr/local/bin/af".to_string(),
        };
        let (_, sw_code, _, sw_diag) =
            super::classify_project_add_refusal(&structured_wins).expect("stdout_code wins");
        assert_eq!(sw_code, "state_root_mismatch");
        assert_eq!(sw_diag["envVarHint"], "AGENT_FLOW_STATE_ROOT");

        let state_root_err = super::AfInvokeError {
            code: "state_root_resolution_failed",
            message: "AGENT_FLOW_STATE_ROOT must be an absolute path: rel/path".to_string(),
        };
        let (sr_status, sr_payload) =
            super::project_add_invoke_error_payload(&state_root_err, data_dir);
        assert_eq!(sr_status, http::StatusCode::BAD_GATEWAY);
        assert_eq!(
            sr_payload["diagnostic"]["envVarHint"],
            "AGENT_FLOW_STATE_ROOT"
        );
        assert!(sr_payload["diagnostic"].get("expectedLockPath").is_none());
        assert!(sr_payload["diagnostic"].get("remediationCommand").is_none());

        let audit_err = super::AfInvokeError {
            code: "af_audit_log_failed",
            message: "disk full".to_string(),
        };
        let (au_status, au_payload) = super::project_add_invoke_error_payload(&audit_err, data_dir);
        assert_eq!(au_status, http::StatusCode::BAD_GATEWAY);
        assert!(au_payload["diagnostic"].get("expectedLockPath").is_none());
        assert!(au_payload["diagnostic"].get("remediationCommand").is_none());
        assert!(au_payload["diagnostic"].get("envVarHint").is_none());
    }

    #[test]
    fn audit_log_caches_seq_and_rotates_preserving_monotonic_seq() {
        let dir = std::env::temp_dir().join(format!(
            "af-audit-rot-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let argv = vec![
            "status".to_string(),
            "--all".to_string(),
            "--board".to_string(),
        ];
        let opts = super::AfInvokeOptions {
            home_dir: &dir,
            cwd: &dir,
            argv: &argv,
            kind: super::AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        };
        for _ in 0..8 {
            super::append_af_call_audit_with_limit(&opts, "/usr/bin/af", Some(0), "", 260)
                .expect("append audit entry");
        }
        let rotated = dir.join("af-calls.jsonl.1");
        let active = dir.join("af-calls.jsonl");
        assert!(
            rotated.is_file(),
            "af-calls.jsonl.1 must exist after rotation"
        );
        assert!(active.is_file(), "active af-calls.jsonl must exist");

        let mut all_seqs = Vec::new();
        for path in [&rotated, &active] {
            let raw = std::fs::read_to_string(path).expect("read audit");
            for line in raw.lines().filter(|l| !l.trim().is_empty()) {
                let val: serde_json::Value = serde_json::from_str(line).expect("json");
                all_seqs.push(val["seq"].as_u64().expect("seq"));
            }
        }
        assert!(!all_seqs.is_empty());
        assert_eq!(*all_seqs.last().expect("last seq"), 8);
        for pair in all_seqs.windows(2) {
            assert_eq!(
                pair[1],
                pair[0] + 1,
                "seqs must remain strictly monotonic: {all_seqs:?}"
            );
        }

        std::fs::remove_file(&active).expect("simulate crash right after rotation rename");
        super::AF_CALLS_LOG_STATE
            .get()
            .expect("audit cache initialized")
            .lock()
            .expect("lock audit cache")
            .remove(&active);
        let backup_last_seq = std::fs::read_to_string(&rotated)
            .expect("read rotated backup")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| v.get("seq").and_then(serde_json::Value::as_u64))
            .max()
            .expect("backup last seq");
        super::append_af_call_audit_with_limit(&opts, "/usr/bin/af", Some(0), "", 10_000)
            .expect("append after crash recovery");
        let recovered_raw = std::fs::read_to_string(&active).expect("read recovered active");
        let recovered_val: serde_json::Value =
            serde_json::from_str(recovered_raw.trim()).expect("parse recovered entry");
        assert_eq!(
            recovered_val["seq"].as_u64(),
            Some(backup_last_seq + 1),
            "seq must continue monotonically from af-calls.jsonl.1 after rotation crash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cost_op_builds_read_only_by_task_argv_and_validates_run_token() {
        let ok = build_af_op_argv(
            "cost",
            &json!({
                "project": "/tmp/demo",
                "run": "01944c10-1234-7000-8000-000000000001",
                "argv": ["--ignored"],
                "card": "ignored-card"
            }),
        )
        .expect("valid cost op")
        .expect("cost op present");
        assert_eq!(
            ok,
            (
                vec![
                    "cost".to_string(),
                    "--run".to_string(),
                    "01944c10-1234-7000-8000-000000000001".to_string(),
                    "--by".to_string(),
                    "task".to_string(),
                ],
                true
            )
        );
        assert_eq!(
            super::default_af_timeout(super::AfCallKind::Read, &ok.0),
            super::AF_READ_TIMEOUT
        );

        for bad in [
            json!({ "run": "run-1" }),
            json!({ "project": "/tmp/demo" }),
            json!({ "project": "/tmp/demo", "run": "" }),
            json!({ "project": "/tmp/demo", "run": "   " }),
            json!({ "project": "/tmp/demo", "run": " run-1" }),
            json!({ "project": "/tmp/demo", "run": "run-1\n" }),
            json!({ "project": "/tmp/demo", "run": "run\u{00a0}1" }),
            json!({ "project": "/tmp/demo", "run": "--all" }),
            json!({ "project": "/tmp/demo", "run": "run 1" }),
            json!({ "project": "/tmp/demo", "run": "../escape" }),
            json!({ "project": "/tmp/demo", "run": "a/b" }),
            json!({ "project": "/tmp/demo", "run": "a\nb" }),
        ] {
            let err = build_af_op_argv("cost", &bad).expect_err("unsafe cost body must fail");
            assert_eq!(err.0, "invalid_request", "unexpected error for {bad}");
        }
        assert_eq!(
            build_af_op_argv("unknown-op-700", &json!({ "project": "/tmp/demo" }))
                .expect("unknown op returns None"),
            None
        );
    }

    #[test]
    fn act_validation_enforces_strict_card_state_spec_binding_and_live_snapshot_guards() {
        let approve_action = json!({
            "op": "approve",
            "approval_id": "tok-1",
            "argv": ["continue", "--run", "run-1", "--approve", "tok-1"]
        });
        let approve_key = super::super::attach_inbox::af_action_key(&approve_action).unwrap();

        for bad_run in [
            json!({ "actions": [approve_action.clone()] }),
            json!({ "card_state": null, "actions": [approve_action.clone()] }),
            json!({ "card_state": 42, "actions": [approve_action.clone()] }),
            json!({ "card_state": "WORKING", "actions": [approve_action.clone()] }),
        ] {
            let err = super::resolve_validated_act_command(
                "run-1",
                "approve",
                0,
                &approve_key,
                &json!({}),
                &bad_run,
            )
            .expect_err("missing or non-NEEDS_YOU card_state must fail closed");
            assert_eq!(err.1, "action_unavailable");
        }

        let dup_run_action = json!({
            "op": "approve",
            "approval_id": "tok-1",
            "argv": ["continue", "--run", "run-1", "--run", "run-other", "--approve", "tok-1"]
        });
        let dup_key = super::super::attach_inbox::af_action_key(&dup_run_action).unwrap();
        let err = super::resolve_validated_act_command(
            "run-1",
            "approve",
            0,
            &dup_key,
            &json!({}),
            &json!({ "card_state": "NEEDS_YOU", "actions": [dup_run_action] }),
        )
        .expect_err("duplicate --run must be rejected");
        assert_eq!(err.1, "action_unavailable");

        let wrong_tok_action = json!({
            "op": "approve",
            "approval_id": "tok-expected",
            "argv": ["continue", "--run", "run-1", "--approve", "tok-other"]
        });
        let wrong_tok_key = super::super::attach_inbox::af_action_key(&wrong_tok_action).unwrap();
        let err = super::resolve_validated_act_command(
            "run-1",
            "approve",
            0,
            &wrong_tok_key,
            &json!({}),
            &json!({ "card_state": "NEEDS_YOU", "actions": [wrong_tok_action] }),
        )
        .expect_err("mismatched approval_id token must be rejected");
        assert_eq!(err.1, "action_unavailable");

        let spec_approve_ok = json!({
            "op": "spec_approve",
            "spec_id": "spec-1",
            "spec_rev": 2,
            "argv": ["spec", "approve", "spec-1", "--worktree", "/tmp/wt-1", "--run", "run-1", "--spec-rev", "2"]
        });
        let spec_approve_key = super::super::attach_inbox::af_action_key(&spec_approve_ok).unwrap();
        let (argv, stdin) = super::resolve_validated_act_command(
            "run-1",
            "spec_approve",
            0,
            &spec_approve_key,
            &json!({}),
            &json!({
                "card_state": "NEEDS_YOU",
                "worktree": "/tmp/wt-1",
                "actions": [spec_approve_ok]
            }),
        )
        .expect("strict spec_approve should pass");
        assert_eq!(argv[0], "spec");
        assert_eq!(argv[1], "approve");
        assert!(stdin.is_none());

        let cross_spec = json!({
            "op": "spec_approve",
            "spec_rev": 2,
            "delta": "abc",
            "argv": ["spec", "confirm", "--worktree", "/tmp/wt-1", "--run", "run-1", "--spec-rev", "2", "--delta", "abc"]
        });
        let cross_key = super::super::attach_inbox::af_action_key(&cross_spec).unwrap();
        let err = super::resolve_validated_act_command(
            "run-1",
            "spec_approve",
            0,
            &cross_key,
            &json!({}),
            &json!({
                "card_state": "NEEDS_YOU",
                "worktree": "/tmp/wt-1",
                "actions": [cross_spec]
            }),
        )
        .expect_err("spec_approve must not execute spec confirm");
        assert_eq!(err.1, "action_unavailable");

        let wrong_wt_confirm = json!({
            "op": "spec_confirm",
            "spec_rev": 2,
            "delta": "abc",
            "argv": ["spec", "confirm", "--worktree", "/tmp/wt-evil", "--run", "run-1", "--spec-rev", "2", "--delta", "abc"]
        });
        let wrong_wt_key = super::super::attach_inbox::af_action_key(&wrong_wt_confirm).unwrap();
        let err = super::resolve_validated_act_command(
            "run-1",
            "spec_confirm",
            0,
            &wrong_wt_key,
            &json!({}),
            &json!({
                "card_state": "NEEDS_YOU",
                "worktree": "/tmp/wt-1",
                "actions": [wrong_wt_confirm]
            }),
        )
        .expect_err("spec_confirm must reject mismatched worktree");
        assert_eq!(err.1, "action_unavailable");

        let revoked_snapshot = json!({
            "state_root": "/tmp/state",
            "projects": [{
                "id": "p1",
                "board": {
                    "cards": [{ "run": "run-1", "card_state": "WORKING" }],
                    "runs": [{ "run": "run-1", "card_state": "NEEDS_YOU", "actions": [approve_action] }]
                }
            }]
        });
        assert!(
            super::extract_live_needs_you_run(&revoked_snapshot, "p1", "run-1", Some("/tmp/state"))
                .is_none()
        );
        let mismatched_root = json!({
            "state_root": "/tmp/other-state",
            "projects": [{
                "id": "p1",
                "board": {
                    "cards": [{ "run": "run-1", "card_state": "NEEDS_YOU" }],
                    "runs": [{ "run": "run-1", "card_state": "NEEDS_YOU", "actions": [] }]
                }
            }]
        });
        assert!(
            super::extract_live_needs_you_run(&mismatched_root, "p1", "run-1", Some("/tmp/state"))
                .is_none()
        );
    }

    #[test]
    fn reconcile_enforces_project_scope_isolation_and_rejects_conflicts() {
        let resolve = |_: SupportedProvider, _: &str| None;
        let (argv, needs_project) = build_screen_af_op_argv(
            "reconcile",
            &json!({"project": "proj-c13", "run": "orphan-term"}),
            &resolve,
        )
        .expect("project reconcile ok")
        .expect("some argv");
        assert_eq!(
            argv,
            vec!["reconcile", "--project", "proj-c13", "--run", "orphan-term"]
        );
        assert!(needs_project);

        let (argv_scoped_all, needs_project_scoped_all) = build_screen_af_op_argv(
            "reconcile",
            &json!({"project": "proj-c13", "all": true}),
            &resolve,
        )
        .expect("scoped --all ok")
        .expect("some argv");
        assert_eq!(
            argv_scoped_all,
            vec!["reconcile", "--project", "proj-c13", "--all"]
        );
        assert!(needs_project_scoped_all);

        let (argv_all, needs_project_all) =
            build_screen_af_op_argv("reconcile", &json!({"all": true}), &resolve)
                .expect("global reconcile ok")
                .expect("some argv");
        assert_eq!(argv_all, vec!["reconcile", "--all"]);
        assert!(!needs_project_all);

        let (argv_empty, needs_project_empty) =
            build_screen_af_op_argv("reconcile", &json!({}), &resolve)
                .expect("empty reconcile ok")
                .expect("some argv");
        assert_eq!(argv_empty, vec!["reconcile"]);
        assert!(!needs_project_empty);

        let (argv_from_flag, needs_project_from_flag) = build_screen_af_op_argv(
            "reconcile",
            &json!({"argv": ["--project", "proj-c13", "--all"]}),
            &resolve,
        )
        .expect("argv --project ok")
        .expect("some argv");
        assert_eq!(
            argv_from_flag,
            vec!["reconcile", "--project", "proj-c13", "--all"]
        );
        assert!(needs_project_from_flag);

        for invalid in [
            json!({"project": "proj-a", "argv": ["--project", "proj-b", "--all"]}),
            json!({"project": "proj-a", "argv": ["--project=proj-b", "--all"]}),
            json!({"project": "proj-a", "argv": ["--project", "proj-a", "--all"]}),
            json!({"argv": ["--project", "proj-a", "--project", "proj-b", "--all"]}),
            json!({"project": "proj-a", "run": "orphan-term", "argv": ["--all"]}),
            json!({"project": "proj-a", "argv": ["--run", "orphan-term", "--all"]}),
            json!({"project": "proj-a", "run": "r1", "argv": ["--run", "r2"]}),
            json!({"argv": ["--run", "r1", "--run", "r2"]}),
            json!({"project": "   ", "all": true}),
            json!({"project": "proj-a", "run": "orphan-term", "all": true}),
            json!({"project": "proj-a", "all": "true"}),
            json!({"project": ["proj-a"], "all": true}),
            json!({"project": "proj-a", "argv": ["--unknown-flag"]}),
        ] {
            let err = build_screen_af_op_argv("reconcile", &invalid, &resolve)
                .expect_err("must fail closed");
            assert_eq!(err.0, "invalid_request", "{invalid}");
        }

        let (argv_doctor, needs_project_doctor) =
            build_screen_af_op_argv("doctor", &json!({"project": "proj-c13"}), &resolve)
                .expect("doctor ok")
                .expect("some argv");
        assert_eq!(argv_doctor, vec!["doctor", "--project", "proj-c13"]);
        assert!(!needs_project_doctor);

        let (argv_doctor_all, _) = build_screen_af_op_argv("doctor", &json!({}), &resolve)
            .expect("doctor without project ok")
            .expect("some argv");
        assert_eq!(argv_doctor_all, vec!["doctor"]);
        let (argv_doctor_flag, _) = build_screen_af_op_argv(
            "doctor",
            &json!({"project": "proj-c13", "argv": ["--project", "proj-c13"]}),
            &resolve,
        )
        .expect("doctor argv ok")
        .expect("some argv");
        assert_eq!(argv_doctor_flag, vec!["doctor", "--project", "proj-c13"]);
        for project in [json!(" "), json!("--fix"), json!(["proj-c13"])] {
            build_screen_af_op_argv("doctor", &json!({"project": project}), &resolve)
                .expect_err("must fail closed");
        }
    }

    #[test]
    fn effort_max_syntax_keeps_the_joined_flag_form() {
        for (syntax, joined) in [
            (super::EffortMaxSyntax::RolePrefixed, "--effort=worker=max"),
            (super::EffortMaxSyntax::Plain, "--effort=max"),
        ] {
            for input in ["--effort=max", "--effort=worker=max"] {
                let argv = vec!["start".to_string(), input.to_string()];
                assert_eq!(
                    super::apply_effort_max_syntax(argv, syntax),
                    vec!["start", joined]
                );
            }
        }
    }
}
