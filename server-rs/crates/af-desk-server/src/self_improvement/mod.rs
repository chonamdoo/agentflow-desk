pub mod project_improvement;
pub mod retro_proposals;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use af_arch_lint::backtest::{
    ArchRuleProposal, BacktestOptions, DEFAULT_BACKTEST_COMMITS, DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
    DEFAULT_MAX_TOTAL_DIFF_BYTES, DismissalStats, MAX_BACKTEST_COMMITS, run_backtest,
    validate_git_branch_ref,
};
use af_arch_lint::bootstrap::build_bootstrap_plan;
use af_arch_lint::schema::validate_config;
use af_arch_lint::toml_io::parse_rules_toml;
use af_desk_db::migrate::DbError;
use af_desk_db::self_improvement::{
    ProposalAuditUpdate, ReplayAttemptInput, validate_proposal_status_or_stage,
};
use af_desk_db::{SelfImprovementSettingsData, read_self_improvement_settings, read_settings_json};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::af_exec::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::batch1_context::db_error_response;
use crate::features::af_cli::context::AfHttpContext;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::parse_json_body_opts;
use crate::http_primitives::{parse_query_map, run_db};
pub use crate::mcp_schema_compat::is_class_b_off as class_b_off;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};
pub use crate::self_improvement_learnings::loop_settings;

use self::retro_proposals::{
    AfRetroRecommendation, AfRetroReport, AttachedLxLesson, ExistingRetroProposalRef,
    IncidentCohortLinkageInput, RetroProposalContext, RetroProposalError, RetroProposalReviewInput,
    RetroProposalReviewProposalRef, derive_verified_ledger_model, evaluate_retro_proposal_review,
    is_valid_code, link_incident_cohort, parse_af_retro_json, parse_af_retro_value,
    project_retro_proposals, render_experience_markdown,
};

fn retro_error_response(
    err: RetroProposalError,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        err.code,
        &err.message,
        csp_host,
        skip_csp,
    )
}

fn read_tracked_incident_count(data_dir: &Path) -> usize {
    let path = data_dir.join("af-incidents-tracking.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|val| val.as_object().map(serde_json::Map::len))
        .unwrap_or(0)
}

fn parse_optional_u64(raw: Option<&str>) -> Option<u64> {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
}

fn parse_verified_run_models(val: Option<&Value>) -> HashMap<String, Option<String>> {
    let mut out = HashMap::new();
    let Some(obj) = val.and_then(Value::as_object) else {
        return out;
    };
    for (k, v) in obj {
        let model = v.as_str().map(ToString::to_string);
        out.insert(k.clone(), model);
    }
    out
}

fn build_projection_context_from_body(
    project_id: String,
    body: &Value,
    provenance: &'static str,
) -> Result<RetroProposalContext, RetroProposalError> {
    let attached_lessons: Vec<AttachedLxLesson> = match body.get("attachedLessons") {
        None | Some(Value::Null) => Vec::new(),
        Some(val) => serde_json::from_value(val.clone()).map_err(|err| {
            RetroProposalError::new(
                "invalid_attached_lesson",
                format!("Invalid attachedLessons: {err}"),
            )
        })?,
    };
    let existing_proposals: Vec<ExistingRetroProposalRef> = match body.get("existingProposals") {
        None | Some(Value::Null) => Vec::new(),
        Some(val) => serde_json::from_value(val.clone()).map_err(|err| {
            RetroProposalError::new(
                "invalid_existing_proposal",
                format!("Invalid existingProposals: {err}"),
            )
        })?,
    };
    let is_ledger = provenance == "ledger";
    Ok(RetroProposalContext {
        project_id,
        provenance,
        model_observed: if is_ledger {
            body.get("modelObserved")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        } else {
            None
        },
        harness_version: body
            .get("harnessVersion")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        verified_run_models: if is_ledger {
            parse_verified_run_models(body.get("verifiedRunModels"))
        } else {
            HashMap::new()
        },
        attached_lessons: if is_ledger {
            attached_lessons
        } else {
            Vec::new()
        },
        existing_proposals,
        min_comparable_runs: body.get("minComparableRuns").and_then(Value::as_u64),
        min_sustained_done_runs_for_subtraction: body
            .get("minSustainedDoneRunsForSubtraction")
            .and_then(Value::as_u64),
    })
}

pub async fn handle_af_retro_route(
    method: &Method,
    path: &str,
    ctx: &AfHttpContext<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/af/retro/proposals" {
        return match *method {
            Method::GET => Some(handle_af_retro_proposals_get(ctx).await),
            Method::POST => Some(handle_af_retro_proposals_post(ctx)),
            _ => None,
        };
    }
    if path == "/af/retro/incident-cohort" && *method == Method::POST {
        return Some(handle_af_retro_incident_cohort_post(ctx));
    }
    None
}

fn project_not_found(ctx: &AfHttpContext<'_>, project_id: &str) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::NOT_FOUND,
        "project_not_found",
        &format!("Project not found: {project_id}"),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_af_retro_proposals_get(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let project_id = q
        .get("project")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    let is_scoped = scope.is_restricted();
    if is_scoped {
        let Some(wanted) = project_id.clone() else {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "A project-scoped mobile session must name one of its projects.",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };
        let visible = run_db(ctx.db, move |db| {
            Ok(scope.allows(Some(&wanted), &Registry::aliases(db)?))
        })
        .await;
        if !visible.unwrap_or(false) {
            return project_not_found(ctx, project_id.as_deref().unwrap_or_default());
        }
    }

    let Some(project_id) = project_id else {
        let res = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: ctx.data_dir,
            argv: &["retro".to_string(), "--json".to_string()],
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        })
        .await;
        return match res {
            Ok(out) => {
                let parsed: Value =
                    serde_json::from_str(&out.stdout).unwrap_or(Value::String(out.stdout.clone()));
                let status = if out.code == Some(0) && !out.timed_out {
                    StatusCode::OK
                } else {
                    StatusCode::BAD_GATEWAY
                };
                json_response_opts(
                    status,
                    &json!({
                        "ok": out.code == Some(0) && !out.timed_out,
                        "code": out.code,
                        "timedOut": out.timed_out,
                        "stdout": out.stdout,
                        "stderr": out.stderr,
                        "data": parsed,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => json_error_opts(
                StatusCode::BAD_GATEWAY,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            ),
        };
    };

    let mut pid_lookup = project_id.clone();
    let project = match run_db(ctx.db, move |db| {
        Registry::aliases(db)?.storage_id(&mut pid_lookup);
        db.get_project(&pid_lookup)
    })
    .await
    {
        Ok(proj) => proj,
        Err(_) => return project_not_found(ctx, &project_id),
    };
    if project.project_mode == af_desk_db::models::ProjectMode::General {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "status": "skipped",
                "reasonCode": "general_project",
                "projectId": project_id,
                "projectMode": "general",
                "skipped": true,
                "notice": GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "proposals": [],
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if project.project_mode == af_desk_db::models::ProjectMode::Mixed {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "status": "skipped",
                "reasonCode": "mixed_scope_unenforceable",
                "projectId": project_id,
                "projectMode": "mixed",
                "skipped": true,
                "notice": MIXED_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "proposals": [],
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let cwd = PathBuf::from(&project.path);
    let res = invoke_af_with_options(AfInvokeOptions {
        home_dir: ctx.data_dir,
        cwd: &cwd,
        argv: &["retro".to_string(), "--json".to_string()],
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await;
    let output = match res {
        Ok(out) if out.code == Some(0) && !out.timed_out => out,
        Ok(out) => {
            let msg = if !out.stderr.trim().is_empty() {
                out.stderr.trim().to_string()
            } else {
                format!("af retro exited {:?}", out.code)
            };
            return json_error_opts(
                StatusCode::BAD_GATEWAY,
                "af_retro_failed",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_GATEWAY,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    let report = match parse_af_retro_json(&output.stdout) {
        Ok(r) => r,
        Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let verified_model = derive_verified_ledger_model(&report);
    let proj_ctx = RetroProposalContext {
        project_id,
        provenance: "ledger",
        model_observed: verified_model,
        harness_version: q.get("harnessVersion").cloned(),
        min_comparable_runs: parse_optional_u64(q.get("minComparableRuns").map(String::as_str)),
        min_sustained_done_runs_for_subtraction: parse_optional_u64(
            q.get("minSustainedDoneRunsForSubtraction")
                .map(String::as_str),
        ),
        ..Default::default()
    };
    match project_retro_proposals(&report, &proj_ctx) {
        Ok(projection) => {
            json_response_opts(StatusCode::OK, &projection, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

fn handle_af_retro_proposals_post(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let project_id = body
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let Some(project_id) = project_id else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_project_id",
            "projectId is required",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(report_val) = body.get("report").or_else(|| body.get("retro")) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_retro_schema",
            "report payload is required",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let report = match report_val {
        Value::String(raw) => parse_af_retro_json(raw),
        other => parse_af_retro_value(other),
    };
    let report = match report {
        Ok(r) => r,
        Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let proj_ctx = match build_projection_context_from_body(project_id, &body, "client") {
        Ok(c) => c,
        Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    match project_retro_proposals(&report, &proj_ctx) {
        Ok(projection) => {
            json_response_opts(StatusCode::OK, &projection, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

fn handle_af_retro_incident_cohort_post(ctx: &AfHttpContext<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let parsed: IncidentCohortLinkageInput = match serde_json::from_value(body) {
        Ok(v) => v,
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_incident_cohort",
                &format!("Invalid incident cohort linkage input: {err}"),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    match link_incident_cohort(&parsed) {
        Ok(mut report) => {
            let tracked = read_tracked_incident_count(ctx.data_dir);
            if let Some(obj) = report.as_object_mut() {
                obj.insert("trackedIncidentStoreCount".to_string(), json!(tracked));
            }
            json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    }
}

pub const UNSHIP_TRIGGER: &str = "Remove the project learning, impossible-task capture and replay hooks when af core supplies project-scoped history and strengthened replay acceptance.";

pub use crate::harness_issue_tool::REPORT_HARNESS_ISSUE;

pub fn harness_issue_descriptor() -> Value {
    json!({
        "name": REPORT_HARNESS_ISSUE,
        "description": "Record an environment or harness failure for the owner to investigate.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "category": {"type":"string","minLength":1,"maxLength":80},
                "summary": {"type":"string","minLength":1,"maxLength":512},
                "evidence": {"type":"string","minLength":1,"maxLength":4096},
                "tool_name": {"type":"string","minLength":1,"maxLength":128}
            },
            "required": ["category","summary","evidence","tool_name"],
            "additionalProperties": false
        },
        "outputSchema": {
            "type":"object","properties":{"seq":{"type":"integer"}},
            "required":["seq"],"additionalProperties":false
        },
        "annotations": crate::mcp_contract::ToolAnnotations::local_write(false).to_json()
    })
}

pub async fn record_harness_issue(
    db: &std::sync::Arc<af_desk_db::DeskDb>,
    session_id: Option<String>,
    args: &Value,
    install_token: &str,
    caller_token: &str,
) -> Result<Value, DbError> {
    let schema = &harness_issue_descriptor()["inputSchema"];
    crate::mcp_contract::validate_value_against_schema(schema, args, REPORT_HARNESS_ISSUE)
        .map_err(|_| DbError::InvalidInput {
            code: "invalid_harness_issue",
            message: "Expected a category, summary, evidence and tool_name within the tool limits"
                .into(),
        })?;
    let mut issue = serde_json::Map::new();
    for key in ["category", "summary", "evidence", "tool_name"] {
        let value = args[key].as_str().unwrap_or_default().trim();
        if value.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_harness_issue",
                message: format!("{key} must contain text"),
            });
        }
        let masked = mask_install_token(&mask_install_token(value, install_token), caller_token);
        issue.insert(
            key.to_owned(),
            json!(af_redact::RedactedText::redact(&masked).as_str()),
        );
    }
    let (seq, _deduplicated) = run_db(db, move |db| {
        db.append_harness_issue_dedup(session_id.as_deref(), &Value::Object(issue))
    })
    .await?;
    Ok(json!({"seq":seq}))
}

fn mask_install_token(text: &str, token: &str) -> String {
    if token.is_empty() {
        text.to_owned()
    } else {
        text.replace(token, "[REDACTED]")
    }
}

pub(crate) async fn capture_rollback(
    ctx: &Batch3Context<'_>,
    session: &af_desk_db::models::SessionRecord,
    checkpoint: i64,
    changed: &[String],
    deleted: &[String],
) -> Result<(), DbError> {
    let Some(pid) = session.project_id.clone() else {
        return Ok(());
    };
    if class_b_off()
        || changed.is_empty() && deleted.is_empty()
        || !loop_settings(ctx.data_dir).is_ok_and(|s| s.capture_review_lessons)
    {
        return Ok(());
    }
    let files = changed
        .iter()
        .chain(deleted)
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let lesson = format!(
        "[rollback] Restored checkpoint {checkpoint} for {}. Verify changes to {files} before retrying.",
        session.purpose
    );
    let lesson = mask_install_token(&lesson, ctx.install_token);
    let source = format!("{}:{checkpoint}", session.id);
    let masked_cause = mask_install_token(&session.purpose, ctx.install_token);
    let masked_changed: Vec<String> = changed
        .iter()
        .take(16)
        .map(|f| mask_install_token(f, ctx.install_token))
        .collect();
    let masked_deleted: Vec<String> = deleted
        .iter()
        .take(16)
        .map(|f| mask_install_token(f, ctx.install_token))
        .collect();
    let affected: Vec<String> = masked_changed
        .iter()
        .chain(masked_deleted.iter())
        .take(16)
        .cloned()
        .collect();
    let rollback_meta = json!({
        "originSessionId": session.id,
        "checkpoint": checkpoint,
        "cause": masked_cause,
        "changedFiles": masked_changed,
        "deletedFiles": masked_deleted,
        "affectedFiles": affected,
    });
    run_db(ctx.db, move |db| {
        db.upsert_self_improvement_lesson_with_metadata(
            &pid,
            &lesson,
            Some(&source),
            Some(&rollback_meta),
        )
    })
    .await?;
    Ok(())
}

fn field<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn has_auto_execute_or_deploy_request(body: &Value) -> bool {
    let keys = [
        "autoExecute",
        "auto_execute",
        "execute",
        "runNow",
        "run_now",
        "autoDeploy",
        "auto_deploy",
        "apply",
        "promote",
        "autoApply",
        "auto_apply",
        "writeFiles",
        "write_files",
    ];
    keys.iter()
        .any(|key| body.get(*key).is_some_and(is_non_false_write_request_value))
}

fn normalize_ws_lower(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn compute_impossible_dedup_key(
    reason: &str,
    asked: &str,
    went_wrong: &str,
    failed_provider: Option<&str>,
    failed_model: Option<&str>,
    source_session_id: Option<&str>,
) -> String {
    let mut hasher = Sha256::new();
    for part in [
        normalize_ws_lower(reason),
        normalize_ws_lower(asked),
        normalize_ws_lower(went_wrong),
        normalize_ws_lower(failed_provider.unwrap_or("")),
        normalize_ws_lower(failed_model.unwrap_or("")),
        normalize_ws_lower(source_session_id.unwrap_or("")),
    ] {
        hasher.update(part.as_bytes());
        hasher.update(b"\x1f");
    }
    let hex = format!("{:x}", hasher.finalize());
    format!("imp_{}", &hex[..24])
}

async fn save_impossible(
    ctx: &Batch3Context<'_>,
    pid: String,
    id: String,
    dedup_key: Option<String>,
    mut payload: Value,
) -> Result<(Value, bool), DbError> {
    for key in [
        "asked",
        "wentWrong",
        "failedModel",
        "failedProvider",
        "sourceSessionId",
        "sourcePrId",
    ] {
        if let Some(text) = payload[key].as_str() {
            payload[key] = json!(mask_install_token(text, ctx.install_token));
        }
    }
    if let Some(arr) = payload.get("evidence").and_then(Value::as_array) {
        let masked: Vec<Value> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|s| json!(mask_install_token(s, ctx.install_token)))
            .collect();
        payload["evidence"] = Value::Array(masked);
    }
    payload["id"] = json!(id);
    payload["kind"] = json!("impossible_task");
    payload["deviceClass"] = json!("class_b");
    payload["cue"] = payload["asked"].clone();
    payload["lesson"] = payload["wentWrong"].clone();
    run_db(ctx.db, move |db| {
        db.get_project(&pid)?;
        db.record_impossible_task(&pid, &id, dedup_key.as_deref(), &payload)
    })
    .await
}

pub(crate) async fn record_review_cap(
    ctx: &Batch3Context<'_>,
    session: &af_desk_db::models::SessionRecord,
    asked: &str,
) -> Result<(), DbError> {
    if let Some(pid) = session.project_id.clone()
        && !class_b_off()
    {
        let cap = af_protocol::MAX_REVIEW_ROUNDS;
        let id = format!("review-cap-{}", session.id);
        let dedup_key = Some(format!("review-cap:{}", session.id));
        save_impossible(
            ctx,
            pid,
            id,
            dedup_key,
            json!({
                "asked": asked,
                "wentWrong": format!("Exceeded MAX_REVIEW_ROUNDS ({cap}) without convergence — step back and reconsider the approach"),
                "reasonCategory": "verification_gap",
                "failedModel": session.model,
                "modelObserved": session.model,
                "failedProvider": session.provider,
                "sourceSessionId": session.id,
                "roundsAttempted": cap,
                "provenance": "ledger",
                "authorId": "system:review_cap",
            }),
        )
        .await?;
    }
    Ok(())
}

async fn impossible_route(
    ctx: &Batch3Context<'_>,
    method: &Method,
    pid: String,
    replay_id: Option<&str>,
) -> Response<Full<Bytes>> {
    if class_b_off() {
        return ctx.err(
            StatusCode::CONFLICT,
            "class_b_disabled",
            "Class B is disabled",
        );
    }
    let b1 = ctx.as_batch1();
    if matches!(*method, Method::GET | Method::HEAD) {
        let rows = run_db(ctx.db, move |db| {
            db.get_project(&pid)?;
            Ok((
                db.list_self_improvement_proposals(&pid)?,
                db.list_provider_accounts()?,
            ))
        })
        .await;
        let (rows, accounts) = match rows {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        };
        let providers = ctx
            .model_discovery
            .snapshot_providers(ctx.data_dir, &accounts);
        let mut models: Vec<&str> = providers
            .iter()
            .filter_map(|p| p["models"].as_array())
            .flatten()
            .filter_map(|m| field(m, "resolvedId").or_else(|| field(m, "id")))
            .filter(|id| *id != "default")
            .collect();
        let query = parse_query_map(ctx.raw_query);
        if let Some(candidate) = query
            .get("candidateModel")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            models.push(candidate);
        }
        let proposals: Vec<_> = rows
            .into_iter()
            .filter(|p| p["kind"] == "impossible_task")
            .map(|mut p| {
                let failed = field(&p["payload"], "failedModel");
                p["replayCandidate"] =
                    json!(p["status"] != "dismissed" && models.iter().any(|m| Some(*m) != failed));
                p
            })
            .collect();
        return json_response_opts(
            StatusCode::OK,
            &json!({"proposals":proposals}),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if let Err(resp) = require_self_improvement_enabled(ctx) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let Some(id) = replay_id {
        return prepare_replay(ctx, pid, id.to_owned(), body).await;
    }
    if has_auto_execute_or_deploy_request(&body) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "auto_execution_blocked",
            "Automatic execution or deployment before human approval is blocked",
        );
    }
    let (Some(asked), Some(went_wrong)) = (field(&body, "asked"), field(&body, "wentWrong")) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_impossible_task",
            "asked and wentWrong are required",
        );
    };
    let Some(reason @ ("unclear_request" | "verification_gap" | "real_model_limit")) =
        field(&body, "reasonCategory")
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_reason_category",
            "Choose unclear_request, verification_gap or real_model_limit",
        );
    };
    let failed_provider = field(&body, "failedProvider");
    let failed_model = field(&body, "failedModel");
    let source_session_id = field(&body, "sourceSessionId");
    let source_pr_id = field(&body, "sourcePrId").or_else(|| field(&body, "prId"));
    let rounds_attempted = body.get("roundsAttempted").and_then(Value::as_u64);
    let dedup_key = compute_impossible_dedup_key(
        reason,
        asked,
        went_wrong,
        failed_provider,
        failed_model,
        source_session_id,
    );
    let mut payload = json!({
        "asked": asked,
        "wentWrong": went_wrong,
        "reasonCategory": reason,
        "failedProvider": failed_provider,
        "failedModel": failed_model,
        "sourceSessionId": source_session_id,
        "sourcePrId": source_pr_id,
        "roundsAttempted": rounds_attempted,
        "provenance": "client",
        "authorId": ctx.actor,
    });
    if let Some(ev) = body.get("evidence") {
        payload["evidence"] = ev.clone();
    }
    if let Some(runs) = body.get("sourceRunIds") {
        payload["sourceRunIds"] = runs.clone();
    }
    match save_impossible(
        ctx,
        pid,
        af_desk_db::write::new_uuid(),
        Some(dedup_key),
        payload,
    )
    .await
    {
        Ok((proposal, deduplicated)) => json_response_opts(
            if deduplicated {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            },
            &json!({"proposal": proposal, "deduplicated": deduplicated}),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn prepare_replay(
    ctx: &Batch3Context<'_>,
    pid: String,
    id: String,
    body: Value,
) -> Response<Full<Bytes>> {
    if has_auto_execute_or_deploy_request(&body) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "auto_execution_blocked",
            "Replay preparation cannot auto-execute or auto-deploy before human approval",
        );
    }
    let Some(model) = field(&body, "model") else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "model_required",
            "A replay model is required",
        );
    };
    let criteria = match &body["acceptanceCriteria"] {
        Value::String(s) => s.lines().collect(),
        Value::Array(items) => items.iter().map(|v| v.as_str().unwrap_or("")).collect(),
        _ => Vec::new(),
    };
    let criteria: Vec<_> = criteria
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "# Done when")
        .map(|s| s.trim_start_matches("- [ ] ").trim())
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .collect();
    if criteria.is_empty() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "acceptance_criteria_required",
            "Supply observable Done when checklist items",
        );
    }
    let Some(command) = field(&body, "verifyCommand") else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "verify_command_required",
            "Supply a verification command",
        );
    };
    let target_pr_id = field(&body, "prId").or_else(|| field(&body, "targetPrId"));
    if !ctx.install_token.is_empty()
        && criteria
            .iter()
            .copied()
            .chain([command, model])
            .chain(target_pr_id)
            .any(|v| v.contains(ctx.install_token))
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_replay_spec",
            "Remove credentials from the replay specification",
        );
    }
    let allow_same = body["allowSameModelWithNewVerification"].as_bool() == Some(true);
    let same_pr_flag = body["samePr"].as_bool() == Some(true);
    let requested_patch_round = body
        .get("patchRound")
        .or_else(|| body.get("round"))
        .and_then(Value::as_u64);
    let max_rounds = af_protocol::MAX_REVIEW_ROUNDS as u64;
    if requested_patch_round.is_some_and(|r| r > max_rounds) {
        return ctx.err(
            StatusCode::CONFLICT,
            "same_pr_round_cap_reached",
            "A 4th incremental patch on the same PR is not allowed; start a fresh approach",
        );
    }
    let mut replay = json!({
        "model": model,
        "acceptanceCriteria": criteria,
        "verifyCommand": command,
        "allowSameModelWithNewVerification": allow_same,
    });
    if let Some(pr_id) = target_pr_id {
        replay["prId"] = json!(pr_id);
    }
    let target_pr_owned = target_pr_id.map(ToString::to_string);
    let result = run_db(ctx.db, move |db| {
        let (spec, payload) = db.record_impossible_replay(
            &pid,
            &id,
            &ReplayAttemptInput {
                replay: &replay,
                allow_same_model: allow_same,
                same_pr_flag,
                target_pr_id: target_pr_owned.as_deref(),
                requested_patch_round,
                max_rounds,
            },
        )?;
        Ok(render_replay_spec(spec, &payload))
    })
    .await;
    match result {
        Ok(spec) => json_response_opts(
            StatusCode::OK,
            &json!({"replaySpec":spec}),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &ctx.as_batch1()),
    }
}

fn render_replay_spec(mut spec: Value, payload: &Value) -> Value {
    let asked = payload["asked"].as_str().unwrap_or_default();
    let failure = payload["wentWrong"].as_str().unwrap_or_default();
    let command = spec["verifyCommand"].as_str().unwrap_or_default();
    let rounds_attempted = payload
        .get("roundsAttempted")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pr_attempt_total = spec
        .get("prAttemptTotal")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cap_reached =
        pr_attempt_total.max(rounds_attempted) >= af_protocol::MAX_REVIEW_ROUNDS as u64;
    let checklist = spec["acceptanceCriteria"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|item| format!("- [ ] {item}"))
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "{asked}\n\nPrevious failure: {failure}\n\n# Done when\n{checklist}\n\nVerify: {command}\n\nBefore you call it done, what are you missing to check your own work?"
    );
    spec["asked"] = json!(asked);
    spec["wentWrong"] = json!(failure);
    spec["prompt"] = json!(prompt);
    spec["lifecyclePhase"] = json!("verification");
    spec["autoExecuted"] = json!(false);
    spec["approvalRequired"] = json!(true);
    spec["autoDeployBlocked"] = json!(true);
    spec["samePrPatchBlocked"] = json!(cap_reached);
    spec["requiresFreshApproach"] = json!(cap_reached);
    spec
}

fn require_self_improvement_enabled(
    ctx: &Batch3Context<'_>,
) -> Result<af_desk_db::SelfImprovementSettingsData, Box<Response<Full<Bytes>>>> {
    loop_settings(ctx.data_dir).map_err(|(code, msg)| {
        let status = if code == "promotion_gated_by_m7_g7" {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::CONFLICT
        };
        Box::new(ctx.err(status, code, msg))
    })
}

pub async fn handle_project_route(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = trimmed.strip_prefix("/projects/")?;
    let (project_id, tail) = rest.split_once('/')?;
    if project_id.is_empty() {
        return None;
    }
    if tail != "self-improvement" && !tail.starts_with("self-improvement/") {
        return None;
    }
    let sub = tail.strip_prefix("self-improvement").unwrap_or("");
    let b1 = ctx.as_batch1();
    let pid = project_id.to_string();

    if sub.is_empty() && matches!(*method, Method::GET | Method::HEAD) {
        let pid_check = pid.clone();
        if let Err(err) = run_db(ctx.db, move |db| db.get_project(&pid_check)).await {
            return Some(db_error_response(err, &b1));
        }
        let settings_raw = read_settings_json(ctx.data_dir);
        let settings = read_self_improvement_settings(&settings_raw);
        let pid_p = pid.clone();
        let pid_l = pid.clone();
        let proposals =
            match run_db(ctx.db, move |db| db.list_self_improvement_proposals(&pid_p)).await {
                Ok(v) => v,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
        let (lessons, slop_meter) = match run_db(ctx.db, move |db| {
            Ok((
                db.list_self_improvement_lessons(&pid_l)?,
                db.self_improvement_slop_meter(&pid_l)?,
            ))
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "projectId": pid,
                "settings": settings,
                "slopMeter": slop_meter,
                "g7PromotionBlocked": true,
                "maxAllowedStage": "proposed",
                "proposals": proposals,
                "lessons": lessons,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if sub == "/reports" || sub.starts_with("/reports/") {
        return project_improvement::handle_reports_route(method, &pid, sub, ctx).await;
    }

    if sub == "/impossible" && matches!(*method, Method::GET | Method::HEAD | Method::POST) {
        return Some(impossible_route(ctx, method, pid, None).await);
    }
    if let Some(id) = sub
        .strip_prefix("/impossible/")
        .and_then(|tail| tail.strip_suffix("/replay"))
        && !id.is_empty()
        && !id.contains('/')
        && *method == Method::POST
    {
        return Some(impossible_route(ctx, method, pid, Some(id)).await);
    }

    if sub == "/refresh" && *method == Method::POST {
        return Some(handle_project_refresh(&pid, ctx).await);
    }

    if sub == "/arch-proposals" && *method == Method::POST {
        return Some(handle_project_arch_proposals(&pid, ctx).await);
    }

    if let Some(prop_tail) = sub.strip_prefix("/proposals/") {
        if let Some(proposal_id) = prop_tail.strip_suffix("/export")
            && !proposal_id.is_empty()
            && !proposal_id.contains('/')
            && matches!(*method, Method::GET | Method::HEAD)
        {
            return Some(handle_proposal_export(&pid, proposal_id, ctx).await);
        }
        if let Some(proposal_id) = prop_tail.strip_suffix("/review")
            && !proposal_id.is_empty()
            && !proposal_id.contains('/')
            && *method == Method::POST
        {
            return Some(handle_proposal_review(&pid, proposal_id, ctx).await);
        }
        if !prop_tail.is_empty() && !prop_tail.contains('/') && *method == Method::PATCH {
            return Some(handle_proposal_patch(&pid, prop_tail, ctx).await);
        }
    }

    if sub == "/lessons" {
        if matches!(*method, Method::GET | Method::HEAD) {
            let pid_l = pid.clone();
            let lessons =
                match run_db(ctx.db, move |db| db.list_self_improvement_lessons(&pid_l)).await {
                    Ok(v) => v,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "projectId": pid, "lessons": lessons }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if *method == Method::POST {
            if class_b_off() {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "class_b_disabled",
                    "Class B is disabled",
                ));
            }
            let settings = match require_self_improvement_enabled(ctx) {
                Ok(s) => s,
                Err(resp) => return Some(*resp),
            };
            if !settings.capture_review_lessons {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "review_lessons_capture_disabled",
                    "Review lesson capture is disabled in Settings",
                ));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let Some(text) = body
                .get("text")
                .or_else(|| body.get("lesson"))
                .and_then(Value::as_str)
            else {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_lesson",
                    "Lesson text is required",
                ));
            };
            let text_owned = mask_install_token(text, ctx.install_token);
            let source_ref = body
                .get("sourceRef")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let pid_check = pid.clone();
            let project = match run_db(ctx.db, move |db| db.get_project(&pid_check)).await {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if project.archived_at.is_some() {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "project_archived",
                    "The project is archived",
                ));
            }
            let pid_w = pid.clone();
            let created = match run_db(ctx.db, move |db| {
                db.upsert_self_improvement_lesson(&pid_w, &text_owned, source_ref.as_deref())
            })
            .await
            {
                Ok(v) => v,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "lesson": created }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    }

    if let Some(lesson_id) = sub.strip_prefix("/lessons/")
        && !lesson_id.is_empty()
        && !lesson_id.contains('/')
        && *method == Method::DELETE
    {
        let pid_d = pid.clone();
        let lid = lesson_id.to_string();
        let forgotten = match run_db(ctx.db, move |db| {
            db.forget_self_improvement_lesson(&pid_d, &lid)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "lessonId": lesson_id, "forgotten": forgotten }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshMode {
    Auto,
    Retro,
    Local,
}

impl RefreshMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Retro => "retro",
            Self::Local => "local",
        }
    }
}

fn parse_refresh_mode(
    body: &Value,
    ctx: &Batch3Context<'_>,
) -> Result<RefreshMode, Box<Response<Full<Bytes>>>> {
    match body.get("mode") {
        None | Some(Value::Null) => Ok(RefreshMode::Retro),
        Some(Value::String(raw)) => match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(RefreshMode::Auto),
            "retro" | "ledger" => Ok(RefreshMode::Retro),
            "local" | "arch" => Ok(RefreshMode::Local),
            _ => Err(Box::new(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_refresh_mode",
                "mode must be one of: auto, retro, local",
            ))),
        },
        Some(_) => Err(Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_refresh_mode",
            "mode must be a string",
        ))),
    }
}

fn has_review_signals(report: &AfRetroReport) -> bool {
    report.review.request_changes > 0
        || report.review.rework_renders > 0
        || report.review.ungrounded_findings > 0
        || report.review.partial_or_failed_coverage > 0
        || report.review.limit_reached > 0
        || report
            .runs
            .iter()
            .any(|run| run.review_request_changes > 0 || run.rework_renders > 0)
}

fn is_review_recommendation(rec: &AfRetroRecommendation) -> bool {
    let cat = rec.category.trim().to_ascii_lowercase();
    let code = rec.code.trim().to_ascii_lowercase();
    let surface = rec
        .target_surface
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    cat.contains("review") || code.contains("review") || surface.contains("review")
}

fn format_review_lesson(rec: &AfRetroRecommendation) -> Option<(String, String)> {
    let code = rec.code.trim();
    let action = rec.action.trim();
    let evidence = rec.evidence.trim();
    let body = match (action.is_empty(), evidence.is_empty()) {
        (true, true) => return None,
        (false, true) => action.to_string(),
        (true, false) => evidence.to_string(),
        (false, false) => format!("{action} ({evidence})"),
    };
    let text = if code.is_empty() {
        body
    } else {
        format!("[{code}] {body}")
    };
    let source_ref = if code.is_empty() {
        "retro:review".to_string()
    } else {
        format!("retro:{code}")
    };
    Some((text, source_ref))
}

fn extract_review_lessons_from_retro(report: &AfRetroReport) -> Vec<(String, String)> {
    let active_review = has_review_signals(report);
    let mut lessons = Vec::new();
    for rec in &report.recommendations {
        if is_review_recommendation(rec)
            && let Some(entry) = format_review_lesson(rec)
        {
            lessons.push(entry);
        }
    }
    if active_review && lessons.is_empty() {
        let has_rework = report.review.request_changes > 0
            || report.review.rework_renders > 0
            || report
                .runs
                .iter()
                .any(|run| run.review_request_changes > 0 || run.rework_renders > 0);
        if has_rework {
            lessons.push((
                "리뷰 수정 요청·재작업이 반복되었습니다. 제출 전 변경 범위와 계약을 먼저 검증하세요."
                    .to_string(),
                "retro:review_rework".to_string(),
            ));
        }
        if report.review.ungrounded_findings > 0 || report.review.partial_or_failed_coverage > 0 {
            lessons.push((
                "근거 미확인 또는 부분 커버리지 리뷰 지적이 발생했습니다. 전체 diff 확인 후 제출하세요."
                    .to_string(),
                "retro:review_coverage".to_string(),
            ));
        }
        if report.review.limit_reached > 0 {
            lessons.push((
                "리뷰 라운드 상한 도달이 발생했습니다. 리뷰 전 자체 점검으로 라운드를 줄이세요."
                    .to_string(),
                "retro:review_limit".to_string(),
            ));
        }
    }
    lessons
}

fn map_arch_proposals_to_values(items: &[ArchRuleProposal]) -> Vec<Value> {
    items
        .iter()
        .map(|p| {
            json!({
                "proposalId": p.proposal_id,
                "kind": p.kind,
                "deviceClass": "J",
                "routingTarget": "text_proposal_only",
                "applyCandidate": false,
                "status": "proposed",
                "maxAllowedStage": "proposed",
                "provenance": p.provenance,
                "authorId": "system:arch_backtest",
                "llmCallsUsed": 0,
                "cue": p.cue,
                "lesson": p.lesson,
                "evidence": p.evidence,
                "removeWhen": p.remove_when,
                "targetPath": p.target_path,
                "suggestedCommand": p.suggested_command,
                "payload": {
                    "ruleId": p.rule_id,
                    "recommendedMode": p.recommended_mode,
                    "fpRatio": p.fp_ratio,
                    "shadowHits": p.shadow_hits,
                    "truePositiveHits": p.true_positive_hits,
                    "estimatedFalsePositives": p.estimated_false_positives,
                    "pairedFixtures": p.paired_fixtures,
                    "proposedTomlPatch": p.proposed_toml_patch,
                    "provenance": p.provenance,
                    "applyCandidate": false,
                }
            })
        })
        .collect()
}

fn load_repo_arch_config(
    repo_path: &Path,
    fallback_config: Option<af_arch_lint::schema::ArchRulesConfig>,
) -> Result<af_arch_lint::schema::ArchRulesConfig, String> {
    let rules_path = repo_path.join(".agent-flow/arch-rules.toml");
    if rules_path.is_file() {
        let raw = fs::read_to_string(&rules_path)
            .map_err(|e| format!("failed to read {}: {e}", rules_path.display()))?;
        let parsed = parse_rules_toml(&raw)?;
        validate_config(&parsed).map_err(|e| e.to_string())?;
        Ok(parsed)
    } else if let Some(config) = fallback_config {
        Ok(config)
    } else {
        Ok(build_bootstrap_plan(repo_path)?.config)
    }
}

async fn run_local_refresh_fallback(
    project_id: &str,
    project_path: &str,
    mode: RefreshMode,
    settings: &SelfImprovementSettingsData,
    fallback_reason: Option<&'static str>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let repo_path = PathBuf::from(project_path);
    let local_proposals = if repo_path.join(".git").exists() {
        match tokio::task::spawn_blocking(move || {
            let config = load_repo_arch_config(&repo_path, None)?;
            let backtest = run_backtest(
                &repo_path,
                &config,
                &BacktestOptions {
                    branch: None,
                    max_commits: DEFAULT_BACKTEST_COMMITS,
                    max_total_diff_bytes: DEFAULT_MAX_TOTAL_DIFF_BYTES,
                    max_per_commit_diff_bytes: DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
                    provenance: "git_history",
                    dismissal_counts: BTreeMap::new(),
                },
            )?;
            Ok::<_, String>(map_arch_proposals_to_values(&backtest.proposals))
        })
        .await
        {
            Ok(Ok(proposals)) => proposals,
            Ok(Err(err)) => return ctx.err(StatusCode::BAD_REQUEST, "arch_backtest_failed", &err),
            Err(err) => {
                return ctx.err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "arch_backtest_task_failed",
                    &format!("arch backtest worker failed: {err}"),
                );
            }
        }
    } else {
        Vec::new()
    };

    let projection_proposals = local_proposals.clone();
    let pid_prop = project_id.to_string();
    let proposals = if local_proposals.is_empty() {
        match run_db(ctx.db, move |db| {
            db.list_self_improvement_proposals(&pid_prop)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        }
    } else {
        match run_db(ctx.db, move |db| {
            db.upsert_self_improvement_proposals(&pid_prop, &local_proposals)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        }
    };

    let pid_lessons = project_id.to_string();
    let lessons = match run_db(ctx.db, move |db| {
        db.list_self_improvement_lessons(&pid_lessons)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "projectId": project_id,
            "settings": settings,
            "g7PromotionBlocked": true,
            "maxAllowedStage": "proposed",
            "mode": mode.as_str(),
            "projection": {
                "schemaVersion": "af-retro-proposals/1",
                "format": "af-retro-proposals/1",
                "projectId": project_id,
                "provenance": "local",
                "fallbackReason": fallback_reason,
                "readOnly": true,
                "llmCallsUsed": 0,
                "proposals": projection_proposals,
            },
            "proposals": proposals,
            "lessons": lessons,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

const GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE: &str =
    "일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.";
const MIXED_PROJECT_CODE_CHECK_SKIP_NOTICE: &str = "혼합 프로젝트라 저장소 전체 코드 점검은 건너뛰었어요. 허용 범위가 강제되는 작업만 실행할 수 있어요.";

async fn handle_project_refresh(
    project_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let settings = match require_self_improvement_enabled(ctx) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let mode = match parse_refresh_mode(&body, ctx) {
        Ok(m) => m,
        Err(resp) => return *resp,
    };
    let mut pid_lookup = project_id.to_string();
    let project = match run_db(ctx.db, move |db| {
        Registry::aliases(db)?.storage_id(&mut pid_lookup);
        db.get_project(&pid_lookup)
    })
    .await
    {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };
    if project.project_mode == af_desk_db::models::ProjectMode::General {
        let pid_lessons = project.id.clone();
        let lessons = run_db(ctx.db, move |db| {
            db.list_self_improvement_lessons(&pid_lessons)
        })
        .await
        .unwrap_or_default();
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "status": "skipped",
                "reasonCode": "general_project",
                "projectId": project_id,
                "projectMode": "general",
                "settings": settings,
                "g7PromotionBlocked": true,
                "maxAllowedStage": "proposed",
                "mode": mode.as_str(),
                "skipped": true,
                "notice": GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "proposals": [],
                "lessons": lessons,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if project.project_mode == af_desk_db::models::ProjectMode::Mixed
        && body.get("retro").or_else(|| body.get("report")).is_none()
    {
        let pid_lessons = project.id.clone();
        let lessons = run_db(ctx.db, move |db| {
            db.list_self_improvement_lessons(&pid_lessons)
        })
        .await
        .unwrap_or_default();
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "status": "skipped",
                "reasonCode": "mixed_scope_unenforceable",
                "projectId": project_id,
                "projectMode": "mixed",
                "settings": settings,
                "g7PromotionBlocked": true,
                "maxAllowedStage": "proposed",
                "mode": mode.as_str(),
                "skipped": true,
                "notice": MIXED_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "proposals": [],
                "lessons": lessons,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let (report, provenance) = if let Some(explicit_retro) =
        body.get("retro").or_else(|| body.get("report"))
    {
        let parsed = match explicit_retro {
            Value::String(raw) => parse_af_retro_json(raw),
            other => parse_af_retro_value(other),
        };
        (parsed, "client")
    } else if mode == RefreshMode::Local {
        return run_local_refresh_fallback(project_id, &project.path, mode, &settings, None, ctx)
            .await;
    } else {
        let cwd = PathBuf::from(&project.path);
        let invoked = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &["retro".to_string(), "--json".to_string()],
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        })
        .await;
        let parsed = match invoked {
            Ok(out) if out.code == Some(0) && !out.timed_out => parse_af_retro_json(&out.stdout),
            Ok(out) => {
                let msg = if !out.stderr.trim().is_empty() {
                    out.stderr.trim().to_string()
                } else {
                    format!("af retro exited {:?}", out.code)
                };
                return ctx.err(StatusCode::BAD_GATEWAY, "af_retro_failed", &msg);
            }
            Err(err) if mode == RefreshMode::Auto && err.code == "tools_lock_missing" => {
                return run_local_refresh_fallback(
                    project_id,
                    &project.path,
                    mode,
                    &settings,
                    Some("tools_lock_missing"),
                    ctx,
                )
                .await;
            }
            Err(err) => return ctx.err(StatusCode::BAD_GATEWAY, err.code, &err.message),
        };
        (parsed, "ledger")
    };

    let report = match report {
        Ok(r) => r,
        Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let mut proj_ctx =
        match build_projection_context_from_body(project_id.to_string(), &body, provenance) {
            Ok(c) => c,
            Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
        };
    if proj_ctx.existing_proposals.is_empty() && body.get("existingProposals").is_none() {
        let pid_existing = project_id.to_string();
        if let Ok(existing_rows) = run_db(ctx.db, move |db| {
            db.list_self_improvement_proposals(&pid_existing)
        })
        .await
        {
            let mut seen_existing: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for row in existing_rows {
                let kind = row.get("kind").and_then(Value::as_str).unwrap_or("");
                if !matches!(
                    kind,
                    "defect_or_design_change" | "gate_first_note" | "lx_experience_draft"
                ) {
                    continue;
                }
                let Some(prop_id) = row.get("id").and_then(Value::as_str).map(str::trim) else {
                    continue;
                };
                let payload = row.get("payload");
                let Some(cat) = payload
                    .and_then(|p| p.get("category"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let Some(code) = payload
                    .and_then(|p| p.get("recommendationCode"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if !is_valid_code(code) {
                    continue;
                }
                let device_class = row
                    .get("deviceClass")
                    .and_then(Value::as_str)
                    .and_then(crate::self_improvement::retro_proposals::normalize_device_class)
                    .unwrap_or("unknown");
                let key = format!("{kind}:{device_class}:{cat}:{code}");
                if !seen_existing.insert(key) {
                    continue;
                }
                let prior_evidence: Vec<String> = row
                    .get("evidence")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let recurrence_count = payload
                    .and_then(|p| p.get("recurrenceCount"))
                    .and_then(Value::as_u64);
                let report_count = row.get("reportCount").and_then(Value::as_u64).or_else(|| {
                    payload
                        .and_then(|p| p.get("reportCount"))
                        .and_then(Value::as_u64)
                });
                let has_active_approval = row.get("status").and_then(Value::as_str)
                    != Some("dismissed")
                    && row
                        .get("approvedBy")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty());
                let effective_ref_review_status = if has_active_approval {
                    row.get("reviewStatus")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                } else {
                    row.get("reviewStatus")
                        .and_then(Value::as_str)
                        .filter(|rs| *rs != "reviewed")
                        .map(ToString::to_string)
                };
                proj_ctx.existing_proposals.push(ExistingRetroProposalRef {
                    proposal_id: prop_id.to_string(),
                    category: cat,
                    recommendation_code: code.to_string(),
                    kind: Some(kind.to_string()),
                    device_class: Some(device_class.to_string()),
                    target_surface: payload
                        .and_then(|p| p.get("targetSurface"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty()),
                    lesson_id: payload
                        .and_then(|p| p.get("lessonId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    suggested_command: row
                        .get("suggestedCommand")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    author_id: payload
                        .and_then(|p| p.get("authorId"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    review_status: effective_ref_review_status,
                    target_path: row
                        .get("targetPath")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    cue: row
                        .get("cue")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    lesson: row
                        .get("lesson")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    remove_when: row
                        .get("removeWhen")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                    prior_evidence,
                    recurrence_count,
                    report_count,
                });
            }
        }
    }
    if provenance == "ledger" {
        proj_ctx.model_observed = derive_verified_ledger_model(&report);
        proj_ctx.verified_run_models.clear();
    }
    let projection = match project_retro_proposals(&report, &proj_ctx) {
        Ok(p) => p,
        Err(err) => return retro_error_response(err, ctx.csp_host, ctx.skip_csp),
    };
    let default_author = if provenance == "ledger" {
        "system:af_retro"
    } else {
        ctx.actor
    };
    let mut projected_items = projection
        .get("proposals")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in &mut projected_items {
        if let Some(obj) = item.as_object_mut() {
            obj.entry("authorId".to_string())
                .or_insert_with(|| json!(default_author));
        }
    }

    let pid_upsert = project_id.to_string();
    let proposals = match run_db(ctx.db, move |db| {
        db.upsert_self_improvement_proposals(&pid_upsert, &projected_items)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };

    if settings.capture_review_lessons && !class_b_off() {
        let extracted = extract_review_lessons_from_retro(&report);
        if !extracted.is_empty() {
            let pid_cap = project_id.to_string();
            if let Err(err) = run_db(ctx.db, move |db| {
                for (text, source_ref) in &extracted {
                    match db.upsert_self_improvement_lesson(
                        &pid_cap,
                        text,
                        Some(source_ref.as_str()),
                    ) {
                        Ok(_) => {}
                        Err(DbError::InvalidInput { .. }) => {}
                        Err(err) => return Err(err),
                    }
                }
                Ok(())
            })
            .await
            {
                return db_error_response(err, &b1);
            }
        }
    }

    let pid_lessons = project_id.to_string();
    let lessons = match run_db(ctx.db, move |db| {
        db.list_self_improvement_lessons(&pid_lessons)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "projectId": project_id,
            "settings": settings,
            "g7PromotionBlocked": true,
            "maxAllowedStage": "proposed",
            "mode": mode.as_str(),
            "projection": projection,
            "proposals": proposals,
            "lessons": lessons,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_proposal_patch(
    project_id: &str,
    proposal_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if let Err(resp) = require_self_improvement_enabled(ctx) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };

    if has_auto_execute_or_deploy_request(&body) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "promotion_gated_by_m7_g7",
            "Automated apply or promotion is blocked by M7/G7",
        );
    }

    if let Some(stage_val) = body.get("stage") {
        let Some(stage_str) = stage_val.as_str() else {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_proposal_stage",
                "stage must be a string",
            );
        };
        if let Err(err) = validate_proposal_status_or_stage(stage_str) {
            return db_error_response(err, &b1);
        }
    }

    let status = match body.get("status") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if let Err(err) = validate_proposal_status_or_stage(s) {
                return db_error_response(err, &b1);
            }
            Some(s.clone())
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_proposal_status",
                "status must be a string",
            );
        }
    };

    let lesson = body
        .get("lesson")
        .and_then(Value::as_str)
        .map(|s| mask_install_token(s, ctx.install_token));
    let remove_when = body
        .get("removeWhen")
        .and_then(Value::as_str)
        .map(|s| mask_install_token(s, ctx.install_token));
    let cancel_reason = body
        .get("cancelReason")
        .or_else(|| body.get("dismissReason"))
        .or_else(|| body.get("reason"))
        .and_then(Value::as_str)
        .map(|s| mask_install_token(s, ctx.install_token));
    let reason_category = body
        .get("reasonCategory")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let actor = ctx.actor.to_string();

    let pid = project_id.to_string();
    let prop_id = proposal_id.to_string();
    match run_db(ctx.db, move |db| {
        db.update_self_improvement_proposal(
            &pid,
            &prop_id,
            &ProposalAuditUpdate {
                status: status.as_deref(),
                lesson: lesson.as_deref(),
                remove_when: remove_when.as_deref(),
                actor: Some(actor.as_str()),
                cancel_reason: cancel_reason.as_deref(),
                reason_category: reason_category.as_deref(),
            },
        )
    })
    .await
    {
        Ok(proposal) => json_response_opts(
            StatusCode::OK,
            &json!({
                "proposal": proposal,
                "g7PromotionBlocked": true,
                "autoDeployBlocked": true,
                "maxAllowedStage": "proposed",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_proposal_review(
    project_id: &str,
    proposal_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if let Err(resp) = require_self_improvement_enabled(ctx) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if has_auto_execute_or_deploy_request(&body) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "promotion_gated_by_m7_g7",
            "Proposal review cannot auto-apply, auto-execute, or promote before M7/G7",
        );
    }

    let authenticated_actor = match validate_reviewer_actor(ctx.actor) {
        Ok(actor) => actor,
        Err(code) => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                code,
                "Authenticated reviewer identity is required",
            );
        }
    };

    let pid_get = project_id.to_string();
    let prop_get = proposal_id.to_string();
    let existing = match run_db(ctx.db, move |db| {
        db.get_self_improvement_proposal(&pid_get, &prop_get)
    })
    .await
    {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };

    if existing.get("status").and_then(Value::as_str) == Some("dismissed") {
        return ctx.err(
            StatusCode::CONFLICT,
            "proposal_dismissed",
            "Dismissed proposal cannot be approved or reviewed",
        );
    }

    let provenance = existing
        .get("provenance")
        .and_then(Value::as_str)
        .unwrap_or("client");
    let raw_stored_author = existing
        .get("payload")
        .and_then(|p| p.get("authorId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "unknown" | "anonymous" | "none" | "null"
                )
        });
    let Some(stored_author_str) = raw_stored_author else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "author_unknown_review_blocked",
            "Proposal author is unknown or missing; approval and self-approval checks cannot proceed",
        );
    };
    if stored_author_str
        .to_ascii_lowercase()
        .starts_with("system:")
        && provenance != "ledger"
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "unverified_system_author_blocked",
            "System author requires verified ledger provenance",
        );
    }
    let stored_author = stored_author_str.to_string();

    if let Some(body_reviewer) = field(&body, "reviewerId")
        && !body_reviewer.eq_ignore_ascii_case(authenticated_actor)
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "identity_spoofing_rejected",
            "reviewerId must match the authenticated actor",
        );
    }
    if let Some(body_author) = field(&body, "authorId")
        && !body_author.eq_ignore_ascii_case(&stored_author)
    {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "identity_spoofing_rejected",
            "authorId cannot override the stored proposal author",
        );
    }

    let device_class = existing
        .get("deviceClass")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let confirmed_device_class = field(&body, "confirmedDeviceClass")
        .unwrap_or("")
        .to_string();
    let author_id = stored_author;
    let reviewer_id = authenticated_actor.to_string();
    let decision = field(&body, "decision").unwrap_or("").to_string();
    let intent = field(&body, "intent").map(ToString::to_string);
    let target_stage = field(&body, "targetStage")
        .or_else(|| field(&body, "stage"))
        .map(ToString::to_string);
    let verified_model = if provenance == "ledger" {
        existing
            .get("modelObserved")
            .and_then(Value::as_str)
            .map(ToString::to_string)
    } else {
        None
    };

    let review_result = evaluate_retro_proposal_review(&RetroProposalReviewInput {
        proposal: RetroProposalReviewProposalRef {
            proposal_id: proposal_id.to_string(),
            device_class,
        },
        confirmed_device_class,
        author_id: author_id.clone(),
        reviewer_id: reviewer_id.clone(),
        decision: decision.clone(),
        intent,
        target_stage,
        model_observed: verified_model,
    });

    if !review_result.allowed {
        let status_code = match review_result.code {
            "stage_locked_before_m7_g7"
            | "self_approval_forbidden"
            | "class_a_or_unknown_must_route_to_defect"
            | "class_j_text_proposal_only" => StatusCode::FORBIDDEN,
            _ => StatusCode::BAD_REQUEST,
        };
        return json_response_opts(
            status_code,
            &json!({
                "error": {
                    "code": review_result.code,
                    "message": review_result.message,
                },
                "review": review_result,
                "g7PromotionBlocked": true,
                "autoDeployBlocked": true,
                "maxAllowedStage": "proposed",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let next_status = if decision == "reject" {
        Some("dismissed")
    } else {
        None
    };
    let cancel_reason = field(&body, "reason")
        .or_else(|| field(&body, "cancelReason"))
        .map(|s| mask_install_token(s, ctx.install_token));
    let review_record = json!({
        "authorId": mask_install_token(&author_id, ctx.install_token),
        "reviewerId": authenticated_actor,
        "authenticatedActor": authenticated_actor,
        "decision": decision,
        "verdict": review_result.verdict,
        "code": review_result.code,
        "resultingStatus": review_result.resulting_status,
        "reason": cancel_reason,
        "expectedSnapshot": {
            "updatedAt": existing.get("updatedAt").cloned().unwrap_or(Value::Null),
            "deviceClass": existing.get("deviceClass").cloned().unwrap_or(Value::Null),
            "modelObserved": existing.get("modelObserved").cloned().unwrap_or(Value::Null),
            "provenance": provenance,
            "authorId": author_id,
            "cue": existing.get("cue").cloned().unwrap_or(Value::Null),
            "lesson": existing.get("lesson").cloned().unwrap_or(Value::Null),
            "removeWhen": existing.get("removeWhen").cloned().unwrap_or(Value::Null),
        },
    });
    let pid_save = project_id.to_string();
    let prop_save = proposal_id.to_string();
    let verdict = review_result.verdict;
    match run_db(ctx.db, move |db| {
        db.record_proposal_review(&pid_save, &prop_save, &review_record, verdict, next_status)
    })
    .await
    {
        Ok(proposal) => json_response_opts(
            StatusCode::OK,
            &json!({
                "review": review_result,
                "proposal": proposal,
                "g7PromotionBlocked": true,
                "autoDeployBlocked": true,
                "maxAllowedStage": "proposed",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_proposal_export(
    project_id: &str,
    proposal_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if let Err(resp) = require_self_improvement_enabled(ctx) {
        return *resp;
    }
    let pid = project_id.to_string();
    let prop_id = proposal_id.to_string();
    let proposal = match run_db(ctx.db, move |db| {
        db.get_self_improvement_proposal(&pid, &prop_id)
    })
    .await
    {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };

    let payload = proposal.get("payload");
    let lesson_id = payload
        .and_then(|p| p.get("lessonId"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("lx-{}", proposal_id.replace('_', "-").to_ascii_lowercase()));
    let target_path = proposal
        .get("targetPath")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!(".agent-flow/lessons/{lesson_id}/EXPERIENCE.md"));
    let cue = proposal.get("cue").and_then(Value::as_str).unwrap_or("");
    let lesson = proposal.get("lesson").and_then(Value::as_str).unwrap_or("");
    let evidence_text = proposal
        .get("evidence")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|s| !s.is_empty())
        .or_else(|| {
            payload
                .and_then(|p| p.get("evidence"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .unwrap_or_default();
    let counter_evidence = payload
        .and_then(|p| p.get("counterEvidence"))
        .and_then(Value::as_str);
    let remove_when = proposal
        .get("removeWhen")
        .and_then(Value::as_str)
        .unwrap_or("");
    let model_observed = proposal.get("modelObserved").and_then(Value::as_str);
    let markdown = render_experience_markdown(
        &lesson_id,
        cue,
        lesson,
        &evidence_text,
        counter_evidence,
        remove_when,
        model_observed,
    );
    let suggested_human_command = proposal
        .get("suggestedCommand")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    json_response_opts(
        StatusCode::OK,
        &json!({
            "proposalId": proposal_id,
            "targetPath": target_path,
            "markdown": markdown,
            "suggestedHumanCommand": suggested_human_command,
            "g7PromotionBlocked": true,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_project_arch_proposals(
    project_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let settings = match require_self_improvement_enabled(ctx) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };

    let apply_keys = [
        "apply",
        "promote",
        "autoApply",
        "writeFiles",
        "auto_apply",
        "write_files",
    ];
    let auto_apply_requested = apply_keys
        .iter()
        .any(|key| body.get(*key).is_some_and(is_non_false_write_request_value));
    if auto_apply_requested {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "promotion_gated_by_m7_g7",
            "Automated CI/rule writes and promotion are blocked by M7/G7; arch-proposals is strictly read-only",
        );
    }
    let stage_keys = [
        "stage",
        "status",
        "targetStage",
        "requestedStage",
        "target_stage",
        "requested_stage",
    ];
    for key in stage_keys {
        if let Some(stage_val) = body.get(key)
            && !stage_val.is_null()
        {
            let Some(stage_str) = stage_val.as_str() else {
                return ctx.err(
                    StatusCode::FORBIDDEN,
                    "promotion_gated_by_m7_g7",
                    "Non-string stage/status mutation is blocked by M7/G7",
                );
            };
            if let Err(err) = validate_proposal_status_or_stage(stage_str) {
                return db_error_response(err, &b1);
            }
        }
    }

    let branch = match body.get("branch") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            if raw.is_empty() {
                None
            } else if let Err(err) = validate_git_branch_ref(raw) {
                return ctx.err(StatusCode::BAD_REQUEST, "invalid_branch", &err);
            } else {
                Some(raw.clone())
            }
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_branch",
                "branch must be a string",
            );
        }
    };

    let mut pid_lookup = project_id.to_string();
    let project = match run_db(ctx.db, move |db| {
        Registry::aliases(db)?.storage_id(&mut pid_lookup);
        db.get_project(&pid_lookup)
    })
    .await
    {
        Ok(p) => p,
        Err(err) => return db_error_response(err, &b1),
    };
    if project.project_mode == af_desk_db::models::ProjectMode::General {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "status": "skipped",
                "reasonCode": "general_project",
                "projectId": project_id,
                "projectMode": "general",
                "skipped": true,
                "notice": GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "g7PromotionBlocked": true,
                "proposals": [],
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if project.project_mode == af_desk_db::models::ProjectMode::Mixed {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "status": "skipped",
                "reasonCode": "mixed_scope_unenforceable",
                "projectId": project_id,
                "projectMode": "mixed",
                "skipped": true,
                "notice": MIXED_PROJECT_CODE_CHECK_SKIP_NOTICE,
                "g7PromotionBlocked": true,
                "proposals": [],
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let max_commits = body
        .get("commits")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, MAX_BACKTEST_COMMITS))
        .unwrap_or(DEFAULT_BACKTEST_COMMITS);
    let max_total_diff_bytes = body
        .get("maxTotalDiffBytes")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(4096, DEFAULT_MAX_TOTAL_DIFF_BYTES))
        .unwrap_or(DEFAULT_MAX_TOTAL_DIFF_BYTES);
    let max_per_commit_diff_bytes = body
        .get("maxPerCommitDiffBytes")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1024, DEFAULT_MAX_PER_COMMIT_DIFF_BYTES))
        .unwrap_or(DEFAULT_MAX_PER_COMMIT_DIFF_BYTES);
    let dismissal_counts: BTreeMap<String, DismissalStats> = match body.get("dismissals") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(val) => match serde_json::from_value(val.clone()) {
            Ok(m) => m,
            Err(err) => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_dismissals",
                    &format!("Invalid dismissals map: {err}"),
                );
            }
        },
    };
    let config_toml_override = body
        .get("configToml")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let repo_path = PathBuf::from(&project.path);
    let computed = tokio::task::spawn_blocking(move || {
        let plan = build_bootstrap_plan(&repo_path)?;
        let config = if let Some(ref raw_override) = config_toml_override {
            let parsed = parse_rules_toml(raw_override)?;
            validate_config(&parsed).map_err(|e| e.to_string())?;
            parsed
        } else {
            load_repo_arch_config(&repo_path, Some(plan.config))?
        };

        let backtest = run_backtest(
            &repo_path,
            &config,
            &BacktestOptions {
                branch,
                max_commits,
                max_total_diff_bytes,
                max_per_commit_diff_bytes,
                provenance: "git_history",
                dismissal_counts,
            },
        )?;
        Ok::<_, String>((plan.discovery, backtest))
    })
    .await;

    let (discovery, backtest) = match computed {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => return ctx.err(StatusCode::BAD_REQUEST, "arch_backtest_failed", &err),
        Err(err) => {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "arch_backtest_task_failed",
                &format!("arch backtest worker failed: {err}"),
            );
        }
    };

    let proposal_values = map_arch_proposals_to_values(&backtest.proposals);

    let persisted = if proposal_values.is_empty() {
        let pid_list = project_id.to_string();
        match run_db(ctx.db, move |db| {
            db.list_self_improvement_proposals(&pid_list)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        }
    } else {
        let pid_upsert = project_id.to_string();
        match run_db(ctx.db, move |db| {
            db.upsert_self_improvement_proposals(&pid_upsert, &proposal_values)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return db_error_response(err, &b1),
        }
    };

    json_response_opts(
        StatusCode::OK,
        &json!({
            "projectId": project_id,
            "settings": settings,
            "g7PromotionBlocked": true,
            "maxAllowedStage": "proposed",
            "applyCandidate": false,
            "llmCallsUsed": 0,
            "provenance": backtest.provenance,
            "discovery": discovery,
            "backtest": backtest,
            "proposals": persisted,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn validate_reviewer_actor(raw: &str) -> Result<&str, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "anonymous" | "proxy") {
        Err("unauthorized_reviewer")
    } else {
        Ok(trimmed)
    }
}

fn is_non_false_write_request_value(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => {
            n.as_i64() != Some(0) && n.as_u64() != Some(0) && n.as_f64() != Some(0.0)
        }
        Value::String(s) => {
            let norm = s.trim().to_ascii_lowercase();
            !norm.is_empty() && norm != "false" && norm != "0" && norm != "no"
        }
        Value::Array(_) | Value::Object(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use af_arch_lint::backtest::ArchRuleProposal;
    use af_arch_lint::schema::{RuleFixtures, RuleMode};

    use super::*;

    #[test]
    fn rejects_unauthenticated_reviewer_actors() {
        for bad in ["", "   ", "anonymous", "proxy"] {
            assert_eq!(validate_reviewer_actor(bad), Err("unauthorized_reviewer"));
        }
        assert_eq!(
            validate_reviewer_actor("desktop_owner:local-human"),
            Ok("desktop_owner:local-human")
        );
        assert_eq!(
            validate_reviewer_actor("mobile:standard"),
            Ok("mobile:standard")
        );
    }

    #[test]
    fn map_arch_proposals_places_author_id_at_top_level() {
        let proposal = ArchRuleProposal {
            proposal_id: "arch-prop-1".to_string(),
            kind: "gate_first_note".to_string(),
            rule_id: "no-raw-sql".to_string(),
            device_class: "J".to_string(),
            routing_target: "text_proposal_only".to_string(),
            apply_candidate: false,
            status: "proposed".to_string(),
            max_allowed_stage: "proposed".to_string(),
            provenance: "git_history".to_string(),
            llm_calls_used: 0,
            recommended_mode: RuleMode::Shadow,
            fp_ratio: 0.0,
            shadow_hits: 2,
            true_positive_hits: 2,
            estimated_false_positives: 0,
            target_path: ".agent-flow/arch-rules.toml".to_string(),
            cue: "When writing DB queries".to_string(),
            lesson: "Use parameterized statements".to_string(),
            evidence: vec!["commit abc".to_string()],
            remove_when: "Zero violations over 5 runs".to_string(),
            paired_fixtures: RuleFixtures {
                positive: "bad_sql()".to_string(),
                negative: "good_sql()".to_string(),
            },
            proposed_toml_patch: "mode = \"blocking\"".to_string(),
            suggested_command: "af-arch-lint check".to_string(),
        };
        let mapped = map_arch_proposals_to_values(&[proposal]);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0]["authorId"], "system:arch_backtest");
        assert!(mapped[0]["payload"].get("authorId").is_none());
    }

    #[test]
    fn render_replay_spec_sets_cap_reached_from_pr_attempt_total() {
        let payload = serde_json::json!({
            "asked": "Fix flaky replay",
            "wentWrong": "Failed on round 2",
            "roundsAttempted": 2,
        });
        let spec_at_cap = render_replay_spec(
            serde_json::json!({
                "verifyCommand": "cargo test",
                "acceptanceCriteria": ["Pass tests"],
                "prAttemptTotal": 3,
            }),
            &payload,
        );
        assert_eq!(spec_at_cap["samePrPatchBlocked"], true);
        assert_eq!(spec_at_cap["requiresFreshApproach"], true);

        let spec_below_cap = render_replay_spec(
            serde_json::json!({
                "verifyCommand": "cargo test",
                "acceptanceCriteria": ["Pass tests"],
                "prAttemptTotal": 2,
            }),
            &payload,
        );
        assert_eq!(spec_below_cap["samePrPatchBlocked"], false);
        assert_eq!(spec_below_cap["requiresFreshApproach"], false);
    }

    #[tokio::test]
    async fn general_project_skips_s2_code_checks_with_notice() {
        let dir = std::env::temp_dir().join(format!(
            "af-s2-general-skip-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = dir.join("data");
        let gen_dir = dir.join("notes");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&gen_dir).unwrap();
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .unwrap(),
        );
        db.create_project(&json!({
            "id": "proj-s2-gen",
            "name": "Notes",
            "path": gen_dir,
            "projectMode": "general"
        }))
        .unwrap();
        let settings_val = json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true
            }
        });
        fs::write(
            data_dir.join("settings.json"),
            serde_json::to_string(&settings_val).unwrap(),
        )
        .unwrap();

        let b2 = std::sync::Arc::new(crate::batch2_state::Batch2State::default());
        let b3 = std::sync::Arc::new(crate::routes_batch3::Batch3State::default());
        let b4 = std::sync::Arc::new(crate::event_hub::Batch4State::default());
        let host_state = crate::routes_wave0::HostRuntimeState::new(af_protocol::HostMode::Normal);
        let ingress = crate::auth::IngressMode::Local;
        let model_discovery = crate::model_discovery::ModelDiscoveryCache::new(None);
        let empty = b"{}";

        let af_ctx = AfHttpContext {
            db: &db,
            actor: "desktop_owner:local-human",
            bearer_token: None,
            recall_scope_override: None,
            data_dir: &data_dir,
            version: "0.1.0",
            install_token: "tok",
            host_state: &host_state,
            model_discovery: None,
            usage_cache: &b2.usage_cache,
            setup_status_cache: &b2.setup_status_cache,
            provider_update: &b2.provider_update,
            diagnostics: &b2.diagnostics,
            mobile_tokens: b2.as_ref(),
            attach_view: None,
            af_attach: None,
            af_projector: None,
            af_cli_probe: None,
            pty_sessions: None,
            session_cleanup: None,
            publish_credential: None,
            composition_locks: Default::default(),
            csp_host: None,
            skip_csp: true,
            raw_query: Some("project=proj-s2-gen"),
            body: empty,
        };
        let retro_resp = handle_af_retro_route(&Method::GET, "/af/retro/proposals", &af_ctx)
            .await
            .expect("matched retro route");
        assert_eq!(retro_resp.status(), StatusCode::OK);
        let retro_bytes = http_body_util::BodyExt::collect(retro_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let retro_json: Value = serde_json::from_slice(&retro_bytes).unwrap();
        assert_eq!(retro_json["status"], "skipped");
        assert_eq!(retro_json["reasonCode"], "general_project");
        assert_eq!(retro_json["skipped"], true);
        assert_eq!(retro_json["notice"], GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE);

        let b3_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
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
            body: empty,
        };
        let refresh_resp = handle_project_refresh("proj-s2-gen", &b3_ctx).await;
        assert_eq!(refresh_resp.status(), StatusCode::OK);
        let refresh_bytes = http_body_util::BodyExt::collect(refresh_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let refresh_json: Value = serde_json::from_slice(&refresh_bytes).unwrap();
        assert_eq!(refresh_json["status"], "skipped");
        assert_eq!(refresh_json["reasonCode"], "general_project");
        assert_eq!(refresh_json["skipped"], true);
        assert_eq!(
            refresh_json["notice"],
            GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE
        );

        let arch_resp = handle_project_arch_proposals("proj-s2-gen", &b3_ctx).await;
        assert_eq!(arch_resp.status(), StatusCode::OK);
        let arch_bytes = http_body_util::BodyExt::collect(arch_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let arch_json: Value = serde_json::from_slice(&arch_bytes).unwrap();
        assert_eq!(arch_json["status"], "skipped");
        assert_eq!(arch_json["reasonCode"], "general_project");
        assert_eq!(arch_json["skipped"], true);
        assert_eq!(arch_json["notice"], GENERAL_PROJECT_CODE_CHECK_SKIP_NOTICE);

        let mixed_dir = dir.join("mixed-proj");
        fs::create_dir_all(&mixed_dir).unwrap();
        db.create_project(&json!({
            "id": "proj-s2-mix",
            "name": "Mixed",
            "path": mixed_dir,
            "projectMode": "mixed",
            "codeScopeGlobs": ["src/**"]
        }))
        .unwrap();
        let af_mixed_ctx = AfHttpContext {
            raw_query: Some("project=proj-s2-mix"),
            ..af_ctx
        };
        let mixed_retro_resp =
            handle_af_retro_route(&Method::GET, "/af/retro/proposals", &af_mixed_ctx)
                .await
                .expect("matched retro route");
        assert_eq!(mixed_retro_resp.status(), StatusCode::OK);
        let mixed_retro_bytes = http_body_util::BodyExt::collect(mixed_retro_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let mixed_retro_json: Value = serde_json::from_slice(&mixed_retro_bytes).unwrap();
        assert_eq!(mixed_retro_json["status"], "skipped");
        assert_eq!(mixed_retro_json["reasonCode"], "mixed_scope_unenforceable");
        assert_eq!(mixed_retro_json["skipped"], true);

        let mixed_refresh_resp = handle_project_refresh("proj-s2-mix", &b3_ctx).await;
        assert_eq!(mixed_refresh_resp.status(), StatusCode::OK);
        let mixed_refresh_bytes = http_body_util::BodyExt::collect(mixed_refresh_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let mixed_refresh_json: Value = serde_json::from_slice(&mixed_refresh_bytes).unwrap();
        assert_eq!(mixed_refresh_json["status"], "skipped");
        assert_eq!(
            mixed_refresh_json["reasonCode"],
            "mixed_scope_unenforceable"
        );
        assert_eq!(mixed_refresh_json["skipped"], true);

        let mixed_arch_resp = handle_project_arch_proposals("proj-s2-mix", &b3_ctx).await;
        assert_eq!(mixed_arch_resp.status(), StatusCode::OK);
        let mixed_arch_bytes = http_body_util::BodyExt::collect(mixed_arch_resp.into_body())
            .await
            .unwrap()
            .to_bytes();
        let mixed_arch_json: Value = serde_json::from_slice(&mixed_arch_bytes).unwrap();
        assert_eq!(mixed_arch_json["status"], "skipped");
        assert_eq!(mixed_arch_json["reasonCode"], "mixed_scope_unenforceable");
        assert_eq!(mixed_arch_json["skipped"], true);
        assert_eq!(
            mixed_arch_json["notice"],
            MIXED_PROJECT_CODE_CHECK_SKIP_NOTICE
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
