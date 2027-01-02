mod archived_turns;
mod conflicts;
mod pr_feedback_fix;
pub(crate) mod resume_recovery;

use af_desk_db::write_sessions::conflicts::CheckedStart;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::material_refs::MATERIAL_REF_KEY;
use af_desk_db::pm_swarm::{HomeTargetBinding, NewHomeTargetBinding, RoleTurnGuard};
use af_desk_db::write::new_uuid;
use af_desk_db::write_sessions::{InitialTurnConflict, TeamCommandSource};
use af_desk_db::write_sessions::{
    TurnOrigin, new_session_provider_id, normalize_session_provider_id, patched_session_provider_id,
};
use af_desk_db::{
    DbError, DeskDb, SessionRecord, is_provider_disabled, read_disabled_providers,
    resolve_session_body_with_enabled_provider,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::work_tasks::{BeforeLeaving, NOT_STOPPED_CODE, Stopped};
use crate::auth::try_decode_uri_component;
use crate::batch1_context::db_error_response;
use crate::chat_attachments::{
    AttachmentError, PendingUploads, prevalidate_body_attachments_on_db,
    register_saved_attachments_as_artifacts_on_tx, rehydrate_saved_attachments_checked,
    rehydrate_saved_attachments_from_body_checked, resolve_and_assign_body_attachments_on_db,
    stage_session_uploads, validate_chat_attachments,
};
use crate::event_hub::Batch4State;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::attach_inbox::{
    AF_INBOX_READ_ONLY_CODE, af_inbox_read_only_message, is_af_inbox_id, split_af_inbox_ids,
};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{parse_query_map, run_db};
use crate::orchestration::home_binding::{
    AmbiguityReason, TargetCandidate, TargetResolution, ambiguous_target_card, message_text,
    raw_message_sha256, resolve_named_target,
};
use crate::orchestration::role_wake::{
    HomeRelayFuture, HomeWakePort, RoleTarget, RoleWakePort, SessionInboxHost, TurnWake, WakeGrant,
    WakeOrigin, WakeProvenance, WakeRequest, authorize_role_wake_with_host_mode,
    authorize_session_turn_with_host_mode, relay_to_existing_pm, wake_role,
};
use crate::project_materials::MaterialSendTarget;
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::session_cli_process::StopState;
use crate::session_runner::{
    SpawnTurnParams, cancel_active_turn, check_queued_team_command, team_command_text,
};
use crate::worktree_identity::{WorktreeIdentity, WorktreeProbe};
use crate::worktree_retirement::{
    SessionCleanupIntent, SessionWorktreeCleanup, WorktreeRemovalOutcome, WorktreeRetirement,
};
use af_desk_db::worktree_claims::{WorktreeOrigin, expected_worktree_fingerprint};

enum ArchivedWorktree {
    None,
    Skipped {
        reason: &'static str,
        message: &'static str,
    },
    DeskCreated {
        path: String,
        probe: WorktreeProbe,
    },
}

struct ManualWorktreeRemovalBody {
    session_id: String,
    project_id: String,
    worktree_path: String,
    expected_fingerprint: String,
}

fn attachment_error_to_db_error(err: AttachmentError) -> DbError {
    match err.status {
        StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE => DbError::InvalidInput {
            code: err.code,
            message: err.message,
        },
        _ => DbError::Conflict {
            code: err.code,
            message: err.message,
        },
    }
}

fn worktree_path_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        Some("/".to_string())
    } else {
        Some(stripped.to_string())
    }
}

fn parse_manual_worktree_removal_body(raw: &[u8]) -> Result<ManualWorktreeRemovalBody, String> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|err| format!("Invalid JSON body: {err}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "Request body must be a JSON object".to_string())?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "sessionId" | "projectId" | "worktreePath" | "expectedFingerprint" | "confirm"
        ) {
            return Err(format!("Unexpected field: {key}"));
        }
    }
    if obj.get("confirm").and_then(Value::as_bool) != Some(true) {
        return Err("confirm must be true".to_string());
    }
    let req_str = |key: &str| -> Result<String, String> {
        obj.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .ok_or_else(|| format!("{key} must be a non-empty string"))
    };
    let expected_fingerprint = req_str("expectedFingerprint")?;
    if expected_fingerprint.len() != 64
        || !expected_fingerprint
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("expectedFingerprint must be a 64-character lowercase hex string".to_string());
    }
    Ok(ManualWorktreeRemovalBody {
        session_id: req_str("sessionId")?,
        project_id: req_str("projectId")?,
        worktree_path: req_str("worktreePath")?,
        expected_fingerprint,
    })
}

fn check_worktree_entry_presence(
    path: &str,
) -> Result<(), (StatusCode, &'static str, &'static str)> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Err((
                StatusCode::NOT_FOUND,
                "worktree_missing",
                "Registered worktree directory does not exist",
            ))
        }
        Err(_) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "worktree_inspection_failed",
            "Could not inspect the registered worktree directory",
        )),
    }
}

async fn handle_get_session_worktree_removal(
    ctx: &Batch3Context<'_>,
    sid: String,
) -> Response<Full<Bytes>> {
    if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only an authenticated owner can inspect manual worktree removal",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let b1 = ctx.as_batch1();
    let sid_c = sid.clone();
    let res = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_c)?;
        if session.is_af_bound() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "af_worktree_forbidden",
                "af-bound sessions are managed by af gc",
            )));
        }
        session.validate_wire_role()?;
        if session.worktree_removed_at.is_some() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_removed",
                "Worktree has already been removed",
            )));
        }
        if session.archived_at.is_none() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "session_not_archived",
                "Archive the session before removing its worktree",
            )));
        }
        let Some(wt_path) = session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Ok(Err((
                StatusCode::NOT_FOUND,
                "worktree_missing",
                "Session has no registered worktree directory",
            )));
        };
        let Some(project_id) = session
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Ok(Err((
                StatusCode::NOT_FOUND,
                "worktree_missing",
                "Session has no bound project for worktree removal",
            )));
        };
        if let Err(err) = check_worktree_entry_presence(wt_path) {
            return Ok(Err(err));
        }
        let Some(reg_fp) = db.get_session_worktree_identity(&sid_c, wt_path)? else {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_identity_unavailable",
                "No registered worktree fingerprint is stored for this session",
            )));
        };
        let Some(expected_fp) = expected_worktree_fingerprint(&sid_c, project_id, wt_path, &reg_fp)
        else {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_identity_unavailable",
                "Could not compute expected worktree fingerprint",
            )));
        };
        let origin = db.get_session_worktree_origin(&sid_c)?;
        Ok(Ok(json!({
            "sessionId": sid_c,
            "projectId": project_id,
            "worktreePath": wt_path,
            "origin": origin.as_str(),
            "expectedFingerprint": expected_fp,
        })))
    })
    .await;
    match res {
        Ok(Ok(payload)) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Ok(Err((status, code, msg))) => {
            json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

fn serialize_session_with_host_login(
    db: &DeskDb,
    session: &SessionRecord,
) -> Result<Value, DbError> {
    let mut value = serde_json::to_value(session)?;
    crate::policy_shadow::enrich_session_host_login_in_use_on_db(db, session, &mut value);
    db.enrich_session_value_pm_pending_wake(&session.id, &mut value)?;
    Ok(value)
}

async fn serialize_session_with_host_login_async(
    ctx: &Batch3Context<'_>,
    session: &SessionRecord,
) -> Value {
    let mut value = serde_json::to_value(session).unwrap_or(Value::Null);
    if (session.account_id.is_some() && !session.role.eq_ignore_ascii_case("pm"))
        || !value.is_object()
    {
        return value;
    }
    let probe = session.clone();
    if let Ok(enriched) = run_db(ctx.db, move |db| {
        let mut val = serde_json::to_value(&probe)?;
        crate::policy_shadow::enrich_session_host_login_in_use_on_db(db, &probe, &mut val);
        db.enrich_session_value_pm_pending_wake(&probe.id, &mut val)?;
        Ok(val)
    })
    .await
    {
        value = enriched;
    }
    value
}

async fn refresh_session_response_value(
    ctx: &Batch3Context<'_>,
    session: &mut SessionRecord,
    registry: &Registry,
    refresh_autonomy: bool,
) -> Value {
    let is_pm = session.role.eq_ignore_ascii_case("pm");
    let (host_login_in_use, pm_pending_wake_count) = if refresh_autonomy
        || session.account_id.is_none()
        || is_pm
    {
        let data_dir = ctx.data_dir.to_path_buf();
        let mut probe = session.clone();
        let res = run_db(ctx.db, move |db| {
            if refresh_autonomy {
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db, &data_dir, &mut probe,
                );
            }
            let mut value = serde_json::to_value(&probe)?;
            crate::policy_shadow::enrich_session_host_login_in_use_on_db(db, &probe, &mut value);
            db.enrich_session_value_pm_pending_wake(&probe.id, &mut value)?;
            let host_login = value
                .get("hostLoginInUse")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let pending = value
                .get(af_desk_db::pm_wake::PM_PENDING_WAKE_COUNT_FIELD)
                .and_then(Value::as_u64);
            Ok((probe.effective_autonomy, host_login, pending))
        })
        .await;
        match res {
            Ok((eff, host_login, pending)) => {
                if refresh_autonomy {
                    session.effective_autonomy = eff;
                }
                (host_login, pending)
            }
            Err(_) => {
                if refresh_autonomy {
                    session.effective_autonomy = Some(
                        af_protocol::policy::AutonomyLevel::ReadOnly
                            .as_str()
                            .to_string(),
                    );
                }
                (false, None)
            }
        }
    } else {
        (false, None)
    };
    registry.session(session);
    let mut value = serde_json::to_value(&*session).unwrap_or(Value::Null);
    if let Some(obj) = value.as_object_mut() {
        if host_login_in_use {
            obj.insert("hostLoginInUse".to_string(), Value::Bool(true));
        }
        if let Some(count) = pm_pending_wake_count {
            obj.insert(
                af_desk_db::pm_wake::PM_PENDING_WAKE_COUNT_FIELD.to_string(),
                json!(count),
            );
        }
    }
    value
}

async fn handle_post_session_worktree_removal(
    ctx: &Batch3Context<'_>,
    sid: String,
) -> Response<Full<Bytes>> {
    if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only an authenticated owner can remove a session worktree",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let req = match parse_manual_worktree_removal_body(ctx.body) {
        Ok(req) => req,
        Err(msg) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_worktree_removal",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let session_lease = ctx.state.session_lock(&sid).lock_owned().await;
    let b1 = ctx.as_batch1();
    let sid_c = sid.clone();
    let req_sid = req.session_id.clone();
    let req_pid = req.project_id.clone();
    let req_path = req.worktree_path.clone();
    let req_fp = req.expected_fingerprint.clone();
    let precheck = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_c)?;
        if session.is_af_bound() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "af_worktree_forbidden",
                "af-bound sessions are managed by af gc",
            )));
        }
        session.validate_wire_role()?;
        if session.worktree_removed_at.is_some() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_removed",
                "Worktree has already been removed",
            )));
        }
        if session.archived_at.is_none() {
            return Ok(Err((
                StatusCode::CONFLICT,
                "session_not_archived",
                "Archive the session before removing its worktree",
            )));
        }
        let Some(wt_path) = session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Ok(Err((
                StatusCode::NOT_FOUND,
                "worktree_missing",
                "Session has no registered worktree directory",
            )));
        };
        if let Err(err) = check_worktree_entry_presence(wt_path) {
            return Ok(Err(err));
        }
        let Some(project_id) = session
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        else {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_binding_mismatch",
                "Session has no bound project for worktree removal",
            )));
        };
        if req_sid != sid_c
            || req_pid != project_id
            || worktree_path_key(&req_path) != worktree_path_key(wt_path)
        {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_binding_mismatch",
                "Worktree removal binding does not match the session record",
            )));
        }
        let Some(reg_fp) = db.get_session_worktree_identity(&sid_c, wt_path)? else {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_identity_unavailable",
                "No registered worktree fingerprint is stored for this session",
            )));
        };
        let Some(expected_fp) = expected_worktree_fingerprint(&sid_c, project_id, wt_path, &reg_fp)
        else {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_identity_unavailable",
                "Could not compute expected worktree fingerprint",
            )));
        };
        if !af_desk_db::channel_pairings::ct_eq_hex_64(&expected_fp, &req_fp) {
            return Ok(Err((
                StatusCode::CONFLICT,
                "worktree_identity_mismatch",
                "Expected worktree confirmation fingerprint does not match",
            )));
        }
        let registry = session_registry(db, &session)?;
        let approved_repo = db
            .get_project(project_id)
            .ok()
            .map(|p| PathBuf::from(p.path));
        let probe = WorktreeIdentity::capture(Path::new(wt_path));
        Ok(Ok((
            project_id.to_string(),
            wt_path.to_string(),
            approved_repo,
            probe,
            registry,
        )))
    })
    .await;
    let (project_id, wt_path, approved_repo, probe, registry) = match precheck {
        Ok(Ok(tuple)) => tuple,
        Ok(Err((status, code, msg))) => {
            return json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp);
        }
        Err(err) => return db_error_response(err, &b1),
    };
    let cleanup = SessionWorktreeCleanup {
        db: Arc::clone(ctx.db),
        realtime: Some(Arc::clone(ctx.realtime)),
        session_id: sid.clone(),
        worktree_path: wt_path,
        intent: SessionCleanupIntent::Manual {
            project_id,
            expected_fingerprint: req.expected_fingerprint,
        },
        retirement: WorktreeRetirement {
            approved_repo_root: approved_repo,
            probe,
            lsp_manager: ctx.state.lsp_manager(),
        },
    }
    .begin(Some(session_lease));
    let result = match cleanup.await {
        Ok(result) => result,
        Err(err) => {
            return json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "worktree_removal_failed",
                &format!("Worktree cleanup task stopped: {err}"),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    if result.outcome.is_removed()
        && let Some(mut updated_session) = result.session
    {
        let session_value =
            refresh_session_response_value(ctx, &mut updated_session, &registry, true).await;
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "session": session_value,
                "worktree": {
                    "status": "removed",
                    "reason": null,
                    "message": result.outcome.message,
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let (status, code) = result.outcome.manual_error_spec();
    let msg = result
        .outcome
        .message
        .as_deref()
        .unwrap_or("Worktree could not be removed");
    json_error_opts(status, code, msg, ctx.csp_host, ctx.skip_csp)
}

fn extract_prompt_text(body: &Value) -> Option<String> {
    if let Some(text) = body
        .get("input")
        .and_then(|v| v.get("text"))
        .or_else(|| body.get("text"))
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(text.to_string());
    }
    let attachments = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())?;
    let labels: Vec<String> = attachments
        .iter()
        .filter_map(|att| {
            att.get("name")
                .or_else(|| att.get("filename"))
                .or_else(|| att.get("path"))
                .or_else(|| att.get("url"))
                .or_else(|| att.get("kind"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .collect();
    if labels.is_empty() {
        Some(format!("User sent {} attachment(s).", attachments.len()))
    } else {
        Some(format!(
            "User sent {} attachment(s): {}",
            attachments.len(),
            labels.join(", ")
        ))
    }
}

#[derive(Debug)]
pub enum SessionTurnDispatchError {
    Db(DbError),
    Attachment(AttachmentError),
    CapabilityUnavailable,
    Recall(crate::conversation_recall::RecallError),
    MobileDevice(crate::auth::MobileDeviceVerifyError),
}

impl From<DbError> for SessionTurnDispatchError {
    fn from(value: DbError) -> Self {
        match &value {
            DbError::Conflict { code, .. }
                if *code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                Self::CapabilityUnavailable
            }
            _ => Self::Db(value),
        }
    }
}

pub(crate) fn session_turn_error_response(
    ctx: &Batch3Context<'_>,
    err: SessionTurnDispatchError,
    b1: &crate::batch1_context::Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        SessionTurnDispatchError::Db(db_err) => db_error_response(db_err, b1),
        SessionTurnDispatchError::Attachment(att_err) => {
            ctx.err(att_err.status, att_err.code, &att_err.message)
        }
        SessionTurnDispatchError::CapabilityUnavailable => {
            crate::providers::agy_read_only_unavailable_response(
                Some(ctx.data_dir),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        SessionTurnDispatchError::Recall(recall_err) => {
            recall_err.into_response(ctx.csp_host, ctx.skip_csp)
        }
        SessionTurnDispatchError::MobileDevice(verify_err) => {
            super::queued_turns::mobile_verify_error_response(ctx, verify_err)
        }
    }
}

pub(super) fn agy_ro_conflict_err() -> DbError {
    crate::session_runner::agy_ro_conflict_db_error()
}

pub(crate) fn session_violates_agy_read_only(
    db: &DeskDb,
    data_dir: &Path,
    session: &SessionRecord,
    provider_override: Option<&str>,
) -> bool {
    crate::session_runner::session_violates_agy_read_only_for_provider(
        db,
        data_dir,
        session,
        provider_override,
    )
}

pub(crate) async fn dispatch_session_turn_action(
    ctx: &Batch3Context<'_>,
    recall_scope: crate::approved_recall::RecallProjectScope,
    sid: String,
    action: String,
    raw_body: Value,
    origin: TurnOrigin,
) -> Result<Value, SessionTurnDispatchError> {
    dispatch_session_turn_action_inner(
        ctx,
        recall_scope,
        sid,
        action,
        raw_body,
        (None, true, origin),
    )
    .await
}

async fn dispatch_granted_role_turn(
    ctx: &Batch3Context<'_>,
    sid: String,
    grant: &WakeGrant,
    body: Value,
    origin: TurnOrigin,
) -> Result<Value, SessionTurnDispatchError> {
    af_desk_db::write_sessions::reject_reserved_client_message_id(&body)?;
    let recall_scope = crate::routes_batch3::recall_scope_for_request(ctx)
        .map_err(SessionTurnDispatchError::Recall)?;
    let mut val = dispatch_session_turn_action_inner(
        ctx,
        recall_scope,
        sid,
        "messages".to_string(),
        body,
        (Some(grant), false, origin),
    )
    .await?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("wake".to_string(), grant.to_json());
    }
    Ok(val)
}

async fn dispatch_session_turn_action_inner(
    ctx: &Batch3Context<'_>,
    recall_scope: crate::approved_recall::RecallProjectScope,
    sid: String,
    action: String,
    raw_body: Value,
    (grant, mint_user_grant, origin): (Option<&WakeGrant>, bool, TurnOrigin),
) -> Result<Value, SessionTurnDispatchError> {
    let is_control = matches!(action.as_str(), "interrupt" | "stop" | "compact");
    let sid_role_check = sid.clone();
    run_db(ctx.db, move |db| {
        db.get_session(&sid_role_check)?.validate_wire_role()?;
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_role_check)?;
        Ok(())
    })
    .await?;
    let selection = if action == "messages" {
        ctx.chat_model_selection(&raw_body).await?
    } else {
        None
    };
    if !is_control {
        let sid_check = sid.clone();
        let sel_provider = selection.as_ref().map(|s| s.provider.clone());
        let data_dir_check = ctx.data_dir.to_path_buf();
        let blocked = run_db(ctx.db, move |db| {
            let session = db.get_session(&sid_check)?;
            Ok(session_violates_agy_read_only(
                db,
                &data_dir_check,
                &session,
                sel_provider.as_deref(),
            ))
        })
        .await?;
        if blocked {
            return Err(SessionTurnDispatchError::CapabilityUnavailable);
        }
    }
    let (effort_patch, service_tier_patch) = if !is_control && selection.is_none() {
        let has_effort = raw_body.get("effort").is_some()
            || raw_body
                .get("input")
                .and_then(|v| v.get("effort"))
                .is_some();
        let raw_service_tier = raw_body
            .get("serviceTier")
            .or_else(|| raw_body.get("service_tier"))
            .or_else(|| {
                raw_body
                    .get("input")
                    .and_then(|v| v.get("serviceTier").or_else(|| v.get("service_tier")))
            });
        if has_effort || raw_service_tier.is_some() {
            let sid_lookup = sid.clone();
            let current = run_db(ctx.db, move |db| db.get_session(&sid_lookup)).await?;
            let effort_patch = if has_effort {
                ctx.validate_default_turn_effort(
                    &raw_body,
                    &current.provider,
                    current.model.as_deref(),
                )?
            } else {
                af_desk_db::write_sessions::TurnEffortPatch::Unchanged
            };
            let service_tier_patch = if raw_service_tier.is_some() {
                crate::session_runner::parse_provider_service_tier_patch(
                    ctx.model_discovery,
                    &current.provider,
                    current.model.as_deref(),
                    raw_service_tier,
                )?
            } else {
                af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged
            };
            (effort_patch, service_tier_patch)
        } else {
            (
                af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
            )
        }
    } else {
        (
            af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
            af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        )
    };
    let (body, saved_attachments) = if matches!(action.as_str(), "messages" | "steer") {
        let data_dir = ctx.data_dir.to_path_buf();
        let sid_att = sid.clone();
        match tokio::task::spawn_blocking(move || {
            stage_session_uploads(&data_dir, &sid_att, &raw_body)
        })
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => return Err(SessionTurnDispatchError::Attachment(err)),
            Err(err) => {
                return Err(SessionTurnDispatchError::Db(DbError::Io(
                    std::io::Error::other(err.to_string()),
                )));
            }
        }
    } else {
        (raw_body, PendingUploads::default())
    };
    let lock = ctx.state.session_lock(&sid);
    let guard = lock.lock().await;
    let env = TurnDispatchEnv::with_scope(ctx, recall_scope)
        .map_err(SessionTurnDispatchError::MobileDevice)?;
    let stopped_sid = sid.clone();
    let reply = dispatch_session_turn_action_locked(
        &env,
        sid,
        action,
        body,
        (selection, effort_patch, service_tier_patch),
        saved_attachments,
        (grant, mint_user_grant, origin),
    )
    .await;
    drop(guard);
    let (mut reply, stop) = env.confirm_stop(&stopped_sid, reply).await?;
    stop.describe(&mut reply);
    Ok(reply)
}

enum StopRequest {
    NotAsked,
    Asked(Option<crate::session_runner::CancelledTurn>),
}

struct TurnDispatchEnv<'a> {
    db: &'a Arc<DeskDb>,
    state: &'a Arc<crate::session_state::SessionRuntimeState>,
    realtime: &'a Arc<Batch4State>,
    data_dir: &'a Path,
    actor: &'a str,
    provenance: crate::policy_shadow::TurnProvenance,
    recall_scope: crate::approved_recall::RecallProjectScope,
    sender_device: Option<af_desk_db::held_queue::VerifiedSenderDevice>,
    side_chat_delivery: Option<Value>,
    stop_request: std::sync::Mutex<StopRequest>,
}

impl<'a> TurnDispatchEnv<'a> {
    async fn confirm_stop(
        &self,
        sid: &str,
        reply: Result<Value, SessionTurnDispatchError>,
    ) -> Result<(Value, StopState), SessionTurnDispatchError> {
        let asked = std::mem::replace(
            &mut *self
                .stop_request
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            StopRequest::NotAsked,
        );
        let StopRequest::Asked(cancelled) = asked else {
            return reply.map(|reply| (reply, StopState::Stopped));
        };
        let has_settled = match cancelled {
            Some(turn) => turn.cli_settled().await,
            None => true,
        };
        let stop = match crate::session_cli_process::finish_stop(self.db, sid).await {
            Ok(StopState::Stopped) if !has_settled => StopState::Stopping(Vec::new()),
            Ok(stop) => stop,
            Err(err) => {
                eprintln!("stop confirmation warning for session {sid}: {err}");
                StopState::Stopping(Vec::new())
            }
        };
        Ok((reply?, stop))
    }

    fn with_scope(
        ctx: &Batch3Context<'a>,
        recall_scope: crate::approved_recall::RecallProjectScope,
    ) -> Result<Self, crate::auth::MobileDeviceVerifyError> {
        let sender_device = super::queued_turns::verified_sender_device_for_ctx(ctx)?;
        Ok(Self {
            db: ctx.db,
            state: &ctx.state.session,
            realtime: ctx.realtime,
            data_dir: ctx.data_dir,
            actor: ctx.actor,
            provenance: crate::policy_shadow::TurnProvenance::for_actor(ctx.actor),
            recall_scope,
            sender_device,
            side_chat_delivery: None,
            stop_request: std::sync::Mutex::new(StopRequest::NotAsked),
        })
    }
}

fn apply_start_meta_policy_fields(
    obj: &mut serde_json::Map<String, Value>,
    base_meta: Option<&Value>,
    grant: af_protocol::policy::ElevationGrant,
    top_blackbox: bool,
) {
    let mut meta_map = obj
        .get("startMeta")
        .or_else(|| obj.get("start_meta"))
        .or(base_meta)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    meta_map.remove("elevation_grant");
    meta_map.insert(
        "elevationGrant".to_string(),
        Value::String(crate::policy_shadow::elevation_grant_as_str(grant).to_string()),
    );
    if top_blackbox {
        meta_map.insert("blackbox".to_string(), Value::Bool(true));
    }
    obj.remove("start_meta");
    obj.insert("startMeta".to_string(), Value::Object(meta_map));
}

pub(crate) async fn deliver_user_message_to_session(
    db: &Arc<DeskDb>,
    state: &Arc<crate::session_state::SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    session_id: &str,
    message: &str,
) -> Result<Value, (String, String)> {
    let body = json!({ "input": { "text": message } });
    deliver_host_turn(
        db,
        state,
        realtime,
        data_dir,
        (session_id, "messages"),
        body,
        true,
    )
    .await
    .map(|(reply, _)| reply)
}

pub(crate) async fn deliver_work_message_to_session(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    session_id: &str,
    message: &af_desk_db::WorkMessage,
) -> Result<Value, (String, String)> {
    let body = json!({
        "input": { "text": message.text },
        "clientMessageId": message.key,
        "whenBusy": "reject",
    });
    deliver_host_turn(
        db,
        &state.session,
        realtime,
        data_dir,
        (session_id, "messages"),
        body,
        false,
    )
    .await
    .map(|(reply, _)| reply)
}

pub(crate) async fn interrupt_work_session(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    session_id: &str,
) -> Result<StopState, (String, String)> {
    let action = (session_id, "interrupt");
    deliver_host_turn(
        db,
        &state.session,
        realtime,
        data_dir,
        action,
        json!({}),
        false,
    )
    .await
    .map(|(_, stop)| stop)
}

const SIDE_CHAT_DELIVER_MAX_CHARS: usize = SIDE_CHAT_QUESTION_MAX_CHARS;
const SIDE_CHAT_IDEMPOTENCY_KEY_MAX_CHARS: usize = 128;
const SIDE_CHAT_TITLE_MAX_CHARS: usize = 80;

fn map_side_chat_delivery_status(raw: &str) -> &'static str {
    match raw {
        "running" | "starting" => "started",
        "queued" => "queued",
        "completed" => "completed",
        "interrupted" => "interrupted",
        _ => "failed",
    }
}

fn sanitize_side_chat_title(raw: Option<&str>) -> String {
    let cleaned = raw
        .map(|s| af_redact::strip_untrusted_control_and_bidi_chars(s, false))
        .unwrap_or_default();
    let redacted = af_redact::redact_text_secrets_untruncated_json(cleaned.trim());
    let single_line = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated =
        af_desk_db::validation::truncate_utf8_chars(&single_line, SIDE_CHAT_TITLE_MAX_CHARS);
    if truncated.is_empty() {
        "Side chat".to_string()
    } else {
        truncated.to_string()
    }
}

pub fn deliver_boxed_side_chat_message_to_parent<'a>(
    db: &'a Arc<DeskDb>,
    state: &'a Arc<crate::session_state::SessionRuntimeState>,
    realtime: &'a Arc<Batch4State>,
    data_dir: &'a Path,
    side_chat_session_id: &'a str,
    raw_message: &'a str,
    idempotency_key: Option<&'a str>,
) -> crate::session_state::SideChatDeliverFuture<'a> {
    Box::pin(deliver_side_chat_message_to_parent(
        db,
        state,
        realtime,
        data_dir,
        side_chat_session_id,
        raw_message,
        idempotency_key,
    ))
}

pub async fn deliver_side_chat_message_to_parent(
    db: &Arc<DeskDb>,
    state: &Arc<crate::session_state::SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    side_chat_session_id: &str,
    raw_message: &str,
    idempotency_key: Option<&str>,
) -> Result<Value, (String, String)> {
    let message = raw_message.trim();
    if message.is_empty() || message.chars().count() > SIDE_CHAT_DELIVER_MAX_CHARS {
        return Err((
            "invalid_params".to_string(),
            format!("`message` must be 1..={SIDE_CHAT_DELIVER_MAX_CHARS} characters"),
        ));
    }
    if af_redact::contains_known_plaintext_secret_prefix(message)
        || matches!(
            af_redact::inspect_chat_markdown_for_persistence(message),
            af_redact::SecretVerdict::Sensitive { .. }
        )
    {
        return Err((
            "secret_in_content".to_string(),
            "`message` looks like it holds a secret; remove it and try again".to_string(),
        ));
    }
    let clean_key = match idempotency_key {
        None => None,
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.chars().count() > SIDE_CHAT_IDEMPOTENCY_KEY_MAX_CHARS
                || trimmed.chars().any(char::is_control)
            {
                return Err((
                    "invalid_params".to_string(),
                    format!(
                        "`idempotencyKey` must be 1..={SIDE_CHAT_IDEMPOTENCY_KEY_MAX_CHARS} printable characters"
                    ),
                ));
            }
            Some(trimmed.to_string())
        }
    };
    let side_id = side_chat_session_id.trim().to_string();
    let message_owned = message.to_string();
    let data_dir_check = data_dir.to_path_buf();
    let verified = run_db(db, move |db| {
        let side_chat = match db.get_session(&side_id) {
            Ok(s) => s,
            Err(DbError::NotFound { .. }) => {
                return Err(DbError::NotFound {
                    code: "session_not_found",
                    message: "Side chat session was not found".to_string(),
                });
            }
            Err(err) => return Err(err),
        };
        if side_chat.archived_at.is_some() || side_chat.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Cannot deliver from an archived side chat".to_string(),
            });
        }
        let Some(parent_id) =
            crate::session_runner::verified_side_chat_parent_id(&side_chat).map(ToOwned::to_owned)
        else {
            return Err(DbError::Forbidden {
                code: "not_side_chat",
                message: "Only a verified side chat session can call deliver_to_parent".to_string(),
            });
        };
        let parent = match db.get_session(&parent_id) {
            Ok(s) => s,
            Err(DbError::NotFound { .. }) => {
                return Err(DbError::NotFound {
                    code: "parent_session_not_found",
                    message: "The parent conversation was deleted or does not exist".to_string(),
                });
            }
            Err(err) => return Err(err),
        };
        parent.validate_wire_role()?;
        if parent
            .forked_from
            .as_ref()
            .and_then(|v| v.get("kind"))
            .and_then(Value::as_str)
            == Some("side_chat")
        {
            return Err(DbError::Conflict {
                code: "invalid_parent_session",
                message: "Parent session cannot be another side chat".to_string(),
            });
        }
        if parent.project_id != side_chat.project_id {
            return Err(DbError::Forbidden {
                code: "cross_project_parent_forbidden",
                message: "Cannot deliver across different projects".to_string(),
            });
        }
        if parent.archived_at.is_some() || parent.status == "archived" {
            let code = if matches!(parent.role.as_str(), "pm" | "orchestrator") {
                "role_session_archived"
            } else {
                "session_archived"
            };
            return Err(DbError::Conflict {
                code,
                message: "Cannot deliver to an archived parent conversation".to_string(),
            });
        }
        if let Some(pid) = parent.project_id.as_deref() {
            match db.get_project(pid) {
                Ok(project) if project.archived_at.is_some() => {
                    return Err(DbError::Conflict {
                        code: "project_archived",
                        message: "Cannot deliver to a parent conversation in an archived project"
                            .to_string(),
                    });
                }
                Ok(_) => {}
                Err(DbError::NotFound { .. }) => {
                    return Err(DbError::NotFound {
                        code: "project_not_found",
                        message: "Parent project was deleted or does not exist".to_string(),
                    });
                }
                Err(err) => return Err(err),
            }
        }
        if session_violates_agy_read_only(db, &data_dir_check, &parent, None) {
            return Err(agy_ro_conflict_err());
        }
        let active_or_latest_turn_id = db.resolve_side_chat_request_turn_id(&side_chat.id)?;
        let side_prov_key = crate::policy_shadow::last_turn_provenance_key(&side_chat.id);
        let side_prov = db
            .get_policy_flag(&side_prov_key)?
            .as_deref()
            .and_then(crate::policy_shadow::TurnProvenance::decode)
            .unwrap_or_else(crate::policy_shadow::TurnProvenance::narrowest);
        let side_actor = format!("session:{}", side_chat.id);
        let delivery_prov = crate::policy_shadow::narrow_turn_provenance(
            side_prov,
            crate::policy_shadow::TurnProvenance::for_actor(&side_actor),
        );
        let title = sanitize_side_chat_title(side_chat.title.as_deref());
        Ok((
            side_chat.id,
            parent.id,
            title,
            active_or_latest_turn_id,
            side_actor,
            delivery_prov,
        ))
    })
    .await
    .map_err(|err| dispatch_error_pair(err.into()))?;

    let (side_id, parent_id, title, turn_id_opt, side_actor, delivery_prov) = verified;
    let hash_input = match clean_key.as_deref() {
        Some(key) => format!("{side_id}\0key\0{key}"),
        None => {
            let scope = turn_id_opt.as_deref().unwrap_or("none");
            format!("{side_id}\0turn\0{scope}\0{message_owned}")
        }
    };
    let digest = af_desk_db::write::sha256_lower_hex(hash_input.as_bytes());
    let client_message_id = format!(
        "{}{digest}",
        af_desk_db::write_sessions::RESERVED_SIDE_CHAT_DELIVER_PREFIX
    );
    let short_id: String = side_id.chars().take(8).collect();
    let formatted_text = format!("[From side chat {short_id}]\n\n{message_owned}");
    let body = json!({
        "input": { "text": formatted_text },
        "clientMessageId": client_message_id,
        "whenBusy": "queue",
    });
    let side_chat_delivery = json!({
        "sessionId": side_id,
        "title": title,
        "turnId": turn_id_opt,
    });
    let env = TurnDispatchEnv {
        db,
        state,
        realtime,
        data_dir,
        actor: &side_actor,
        provenance: delivery_prov,
        recall_scope: crate::approved_recall::RecallProjectScope::Unrestricted,
        sender_device: None,
        side_chat_delivery: Some(side_chat_delivery),
        stop_request: std::sync::Mutex::new(StopRequest::NotAsked),
    };
    let lock = state.session_lock(&parent_id);
    let _guard = lock.lock().await;
    let dispatched = dispatch_session_turn_action_locked(
        &env,
        parent_id.clone(),
        "messages".to_string(),
        body,
        (
            None,
            af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
            af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        ),
        PendingUploads::default(),
        (None, false, TurnOrigin::Host),
    )
    .await
    .map_err(dispatch_error_pair)?;
    let raw_status = dispatched
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("failed");
    let delivery_status = map_side_chat_delivery_status(raw_status);
    let duplicate = dispatched.get("duplicate").and_then(Value::as_bool) == Some(true);
    let turn_id = dispatched
        .get("turnId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let item_id = dispatched
        .get("itemId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(json!({
        "parentSessionId": parent_id,
        "sideChatSessionId": side_id,
        "turnId": turn_id,
        "itemId": item_id,
        "deliveryStatus": delivery_status,
        "duplicate": duplicate,
        "clientMessageId": client_message_id,
    }))
}

async fn deliver_host_turn(
    db: &Arc<DeskDb>,
    state: &Arc<crate::session_state::SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    (session_id, action): (&str, &str),
    body: Value,
    clear_auto_pause: bool,
) -> Result<(Value, StopState), (String, String)> {
    let env = TurnDispatchEnv {
        db,
        state,
        realtime,
        data_dir,
        actor: "bot:pm_runtime",
        provenance: crate::policy_shadow::TurnProvenance::for_actor("bot:pm_runtime"),
        recall_scope: crate::approved_recall::RecallProjectScope::Unrestricted,
        sender_device: None,
        side_chat_delivery: None,
        stop_request: std::sync::Mutex::new(StopRequest::NotAsked),
    };
    let sid = session_id.to_string();
    let lookup = sid.clone();
    let data_dir_check = data_dir.to_path_buf();
    let blocked = run_db(db, move |db| {
        let session = db.get_session(&lookup)?;
        Ok(session_violates_agy_read_only(
            db,
            &data_dir_check,
            &session,
            None,
        ))
    })
    .await
    .map_err(|err| dispatch_error_pair(err.into()))?;
    if blocked {
        return Err(dispatch_error_pair(
            SessionTurnDispatchError::CapabilityUnavailable,
        ));
    }
    let lock = state.session_lock(&sid);
    let guard = lock.lock().await;
    let reply = dispatch_session_turn_action_locked_inner(
        &env,
        sid,
        (action.to_string(), None),
        body,
        (
            None,
            af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
            af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
        ),
        PendingUploads::default(),
        (None, false, TurnOrigin::Host),
        clear_auto_pause,
    )
    .await
    .map(|(val, _)| val);
    drop(guard);
    env.confirm_stop(session_id, reply)
        .await
        .map_err(dispatch_error_pair)
}

pub(crate) fn dispatch_error_pair(err: SessionTurnDispatchError) -> (String, String) {
    dispatch_error_pair_ref(&err)
}

fn dispatch_error_pair_ref(err: &SessionTurnDispatchError) -> (String, String) {
    match err {
        SessionTurnDispatchError::Db(DbError::Conflict { code, message })
        | SessionTurnDispatchError::Db(DbError::NotFound { code, message })
        | SessionTurnDispatchError::Db(DbError::InvalidInput { code, message })
        | SessionTurnDispatchError::Db(DbError::Forbidden { code, message }) => {
            ((*code).to_string(), message.clone())
        }
        SessionTurnDispatchError::Db(other) => ("db_error".to_string(), other.to_string()),
        SessionTurnDispatchError::Attachment(att) => (att.code.to_string(), att.message.clone()),
        SessionTurnDispatchError::CapabilityUnavailable => (
            crate::providers::CAPABILITY_UNAVAILABLE_CODE.to_string(),
            crate::providers::agy_read_only_unavailable_message(),
        ),
        SessionTurnDispatchError::Recall(recall_err) => {
            (recall_err.code.to_string(), recall_err.message.clone())
        }
        SessionTurnDispatchError::MobileDevice(
            crate::auth::MobileDeviceVerifyError::Unauthorized,
        ) => (
            "unauthorized".to_string(),
            "모바일 기기 인증 정보를 다시 확인해 주세요.".to_string(),
        ),
        SessionTurnDispatchError::MobileDevice(
            crate::auth::MobileDeviceVerifyError::InvalidScope,
        ) => (
            "forbidden".to_string(),
            "모바일 기기 권한을 다시 확인해 주세요.".to_string(),
        ),
    }
}

type QueuedMessageClaim = (
    Option<af_desk_db::models::QueuedMessageRecord>,
    Vec<af_desk_db::models::QueuedMessageRecord>,
);

async fn dispatch_session_turn_action_locked(
    env: &TurnDispatchEnv<'_>,
    sid: String,
    action: String,
    body: Value,
    models: (
        Option<af_desk_db::write_sessions::ChatTurnModel>,
        af_desk_db::write_sessions::TurnEffortPatch,
        af_desk_db::write_sessions::TurnServiceTierPatch,
    ),
    pending: PendingUploads,
    flags: (Option<&WakeGrant>, bool, TurnOrigin),
) -> Result<Value, SessionTurnDispatchError> {
    dispatch_session_turn_action_locked_inner(
        env,
        sid,
        (action, None),
        body,
        models,
        pending,
        flags,
        false,
    )
    .await
    .map(|(val, _)| val)
}

fn team_project<'a>(session: &'a SessionRecord, data_dir: &Path) -> Option<&'a String> {
    session.project_id.as_ref().filter(|_| {
        session.role == "pm"
            && crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir))
    })
}

struct PmTeamCommand {
    project_id: String,
    provider: String,
    model: String,
    effort: Option<String>,
    account: Option<String>,
    text: String,
}

impl PmTeamCommand {
    fn record(
        self,
        db: &DeskDb,
        sid: &str,
        body: &Value,
        auto_approve: bool,
        role_guard: Option<&RoleTurnGuard>,
        source: TeamCommandSource<'_>,
    ) -> Result<Value, DbError> {
        let Self {
            project_id,
            provider,
            model,
            effort,
            account,
            text,
        } = self;
        let plan_id = format!("team-{}", new_uuid());
        let slice_id = format!("slice-{plan_id}");
        let request_id = af_desk_db::plan_slice_request_id(&plan_id, "team", 1);
        let title: String = text
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("팀 작업")
            .trim()
            .chars()
            .take(80)
            .collect();
        let body_json = json!({
            "baseOid": "team",
            "slices": [{
                "ref": "team",
                "task": text,
                "ownedPaths": [],
                "acceptanceCommand": "",
                "provider": provider,
                "model": model,
                "effort": effort,
                "accountId": account,
                "composition": null,
                "completion": "human_approval",
                "kind": af_desk_db::TEAM_COMMAND_TASK_KIND,
                "title": title,
                "dependsOn": [],
            }]
        })
        .to_string();
        let plan_sha = raw_message_sha256(&body_json);
        let (_, _, estop_epoch) = db.get_estop_state()?;
        let task = af_desk_db::NewPmWorkTask {
            slice: af_desk_db::NewPmSwarmSlice {
                slice_id,
                project_id: project_id.clone(),
                mode: af_desk_db::SliceMode::Plan,
                provenance: af_desk_db::SliceProvenance::User,
                declared_owned_paths_json: "[]".to_string(),
                plan_id: Some(plan_id.clone()),
                plan_sha: Some(plan_sha.clone()),
                authorized_estop_epoch: estop_epoch,
                request_id,
                pinned_provider: provider,
                pinned_model: model,
                pinned_effort: effort,
            },
            completion: af_desk_db::WorkCompletion::HumanApproval,
            kind: Some(af_desk_db::TEAM_COMMAND_TASK_KIND.to_string()),
            title: Some(title),
            depends_on: Vec::new(),
        };
        let tasks = [task];
        let plan_input = af_desk_db::PmWorkPlanInput {
            parent_session_id: sid,
            project_id: &project_id,
            plan_id: &plan_id,
            plan_sha: &plan_sha,
            body_json: &body_json,
            tasks: &tasks,
        };
        let (_, val) =
            db.create_pm_team_command_task(&plan_input, auto_approve, role_guard, body, source)?;

        Ok(val)
    }
}

async fn dispatch_session_turn_action_locked_inner(
    env: &TurnDispatchEnv<'_>,
    sid: String,
    (action, send_now_queued_message_id): (String, Option<String>),
    body: Value,
    (selection, effort_patch, service_tier_patch): (
        Option<af_desk_db::write_sessions::ChatTurnModel>,
        af_desk_db::write_sessions::TurnEffortPatch,
        af_desk_db::write_sessions::TurnServiceTierPatch,
    ),
    mut pending: PendingUploads,
    (grant, mint_user_grant, origin): (Option<&WakeGrant>, bool, TurnOrigin),
    clear_auto_pause: bool,
) -> Result<(Value, Option<QueuedMessageClaim>), SessionTurnDispatchError> {
    let recall_scope_for_db = env.recall_scope.clone();
    let is_control = matches!(action.as_str(), "interrupt" | "stop" | "compact");
    let interrupts_queued = action_interrupts_queued_turns(&action, &body);
    super::prior_work_attempt::reject_if_prior_attempt(env.db, &sid).await?;

    if action == "compact" {
        let sid_check = sid.clone();
        let body_check = body.clone();
        run_db(env.db, move |db| {
            db.precheck_compact_focus(&sid_check, &body_check)
        })
        .await?;
    }
    let compact_already_pending = if action == "compact" {
        let sid_noop = sid.clone();
        run_db(env.db, move |db| {
            db.is_session_manual_compact_noop(&sid_noop)
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    let is_stop = matches!(action.as_str(), "stop" | "interrupt");
    let mut stopped_a_turn =
        is_control && !is_stop && !compact_already_pending && cancel_active_turn(env.state, &sid);
    if !is_control {
        crate::session_cli_process::refresh_unverified_for_session(env.db, &sid).await;
    }
    let act = action.clone();
    let sid_c = sid.clone();
    let data_dir_for_db = env.data_dir.to_path_buf();
    let actor_for_db = env.actor.to_string();
    let is_owner = crate::http_primitives::is_owner_approval_actor(env.actor);
    let sender_device_for_db = env.sender_device.clone();
    let side_chat_delivery_for_db = env.side_chat_delivery.clone();
    let mut body = body;
    let granted = grant.cloned();
    let metrics_enabled = crate::decision_metrics::is_enabled();
    let host_mode = env.state.current_host_mode();
    let turn_provenance = env.provenance;
    let provider_update_action = Arc::clone(&env.state.env.provider_update);
    let state_for_concurrency = Arc::clone(env.state);
    let reserved_account_turn: Arc<
        std::sync::Mutex<Option<crate::routes_batch3::ActiveAccountTurnReservation>>,
    > = Arc::new(std::sync::Mutex::new(None));
    let reserved_account_turn_db = Arc::clone(&reserved_account_turn);
    let send_now_mid_for_db = send_now_queued_message_id;
    let recorded = run_db(env.db, move |db| {
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_c)?;
        let cancelled_turn_ids = if interrupts_queued {
            db.list_non_held_queued_turn_ids(&sid_c)?
        } else {
            Vec::new()
        };
        let mut pending_rotation_commit: Option<(String, i64, bool)> = None;
        let mut team_command = None;
        let (role_guard, turn_grant) = if is_control {
            (None, None)
        } else {
            let current = db.get_session(&sid_c)?;
            let req_provider = selection
                .as_ref()
                .map(|s| s.provider.as_str())
                .unwrap_or(&current.provider);
            let req_model = selection
                .as_ref()
                .map(|s| s.model.as_str())
                .or(current.model.as_deref());
            let current_account = current.account_id.as_deref();
            let req_account = match selection.as_ref() {
                Some(s) => s.account_after(&current.provider, current_account),
                None => current_account,
            };
            let cross_parent_control = crate::policy_shadow::claimed_parent_differs(
                body.get("parentSessionId")
                    .or_else(|| body.get("input").and_then(|i| i.get("parentSessionId")))
                    .and_then(Value::as_str),
                current.parent_session_id.as_deref(),
            );
            let settings = af_desk_db::read_settings_json(&data_dir_for_db);
            let raw_autonomy =
                crate::session_runner::resolve_raw_session_autonomy_on_db(db, &settings, &current);
            let autonomy = crate::policy_shadow::build_session_autonomy_input(
                db,
                &settings,
                &current,
                &raw_autonomy,
                req_model,
                Some(turn_provenance),
            );
            let write_targets =
                crate::policy_shadow::resolve_session_write_targets_on_db(db, &current, &autonomy);
            let picks_host_login = selection.as_ref().is_some_and(|s| s.picks_host_login());
            let effective_account = if picks_host_login {
                req_account.map(ToString::to_string)
            } else {
                crate::session_runner::effective_chat_account_id(
                    db,
                    &sid_c,
                    req_provider,
                    req_account,
                )?
            };
            let policy_account = crate::policy_shadow::precheck_account(
                db,
                req_provider,
                effective_account.as_deref(),
            );
            let mut fallback_req_account: Option<String> = None;
            let mut chat_account_unavailable = !picks_host_login
                && crate::session_runner::chat_account_is_unavailable(
                    db,
                    &sid_c,
                    req_provider,
                    effective_account.as_deref(),
                )?;
            let skip_chat_account_readiness = chat_account_unavailable
                && !crate::policy_shadow::account_belongs_to_other_provider_on_db(
                    db,
                    req_provider,
                    policy_account,
                )
                && (db.session_has_client_message(&sid_c, &body)?
                    || crate::session_runner::calls_a_bot(db, &body)?);
            let session_owner_initiator = db
                .session_usage_attribution(&sid_c)
                .ok()
                .flatten()
                .is_some_and(|attr| attr.initiator_kind == af_desk_db::UsageInitiatorKind::Owner);
            let actor_is_strict_owner = is_owner
                && session_owner_initiator
                && crate::policy_shadow::elevation_grant_for_actor(&actor_for_db)
                    == af_protocol::policy::ElevationGrant::Owner;
            if chat_account_unavailable
                && !skip_chat_account_readiness
                && actor_is_strict_owner
                && crate::account_failover::is_owner_rotation_enabled_for(
                    &data_dir_for_db,
                    req_provider,
                    true,
                )
            {
                let expected_ver = db.get_session_account_version(&sid_c)?;
                let mut accounts = db.list_provider_accounts().unwrap_or_default();
                let probes = crate::provider_secrets_store::read_probes_map(&data_dir_for_db);
                crate::account_failover::merge_probe_snapshots_into_accounts(
                    &mut accounts,
                    &probes,
                );
                let windows = db.usage_limits().map(|r| r.windows).unwrap_or_default();
                let settings =
                    af_desk_db::settings::read_account_failover_settings_from_dir(&data_dir_for_db);
                let caps = crate::account_failover::provider_account_capabilities_for(req_provider);
                let now_ms = chrono::Utc::now().timestamp_millis();
                if let crate::account_failover::BackupSelectionOutcome::Selected(cand) =
                    crate::account_failover::select_next_backup_account(
                        &crate::account_failover::BackupSelectionRequest {
                            provider: req_provider,
                            provider_capabilities: caps,
                            settings: &settings,
                            accounts: &accounts,
                            windows: &windows,
                            current_account_id: effective_account.as_deref(),
                            attempted_account_ids: &[],
                            now_ms,
                            class_b_disabled: false,
                        },
                    )
                {
                    let has_prior_turns = db
                        .latest_prior_session_turn_outcome(&sid_c, "")
                        .ok()
                        .flatten()
                        .is_some();
                    pending_rotation_commit = Some((cand.id.clone(), expected_ver, has_prior_turns));
                    fallback_req_account = Some(cand.id);
                    chat_account_unavailable = false;
                }
            }
            let req_account = fallback_req_account.as_deref().or(req_account);
            let policy_account = crate::policy_shadow::precheck_account(
                db,
                req_provider,
                fallback_req_account
                    .as_deref()
                    .or(effective_account.as_deref()),
            );
            let account_ready = if skip_chat_account_readiness {
                true
            } else {
                crate::policy_shadow::is_requested_account_ready_on_db(
                    db,
                    req_provider,
                    policy_account,
                )?
            };
            crate::policy_shadow::seed_provider_policy_logged(
                db,
                &data_dir_for_db,
                "provider_policy",
            );
            let provider_contract =
                crate::policy_shadow::provider_contract_input_for_accounts_on_db(
                    db,
                    req_provider,
                    &[policy_account],
                    cross_parent_control,
                );
            if let Err(reason) = crate::policy_shadow::enforce_provider_policy_with_stop(
                crate::policy_shadow::ProviderPolicyStopParams {
                    provider_contract,
                    stop: af_protocol::policy::StopInput {
                        host_mode,
                        estop: crate::policy_shadow::read_estop_fail_closed(db),
                        scope_paused: false,
                        project_paused: false,
                    },
                    data_dir: &data_dir_for_db,
                    requested_provider: req_provider,
                    requested_model: req_model,
                    requested_account: policy_account,
                    account_ready,
                    backup_accounts: Vec::new(),
                    write_targets,
                    autonomy,
                },
            ) {
                return Err(crate::policy_shadow::stop_deny_db_error_for_account(
                    db,
                    req_provider,
                    policy_account,
                    reason,
                ));
            }
            if !current.is_af_bound()
                && provider_update_action.is_provider_id_updating(req_provider)
            {
                return Err(crate::provider_update::provider_update_in_progress_db_error());
            }
            if chat_account_unavailable && !skip_chat_account_readiness {
                if let Some((code, message)) =
                    crate::policy_shadow::session_account_auth_conflict_on_db(
                        db,
                        req_provider,
                        policy_account,
                    )
                {
                    return Err(DbError::Conflict {
                        code,
                        message: message.to_string(),
                    });
                }
                return Err(DbError::Conflict {
                    code: "account_unavailable",
                    message: crate::session_runner::CHAT_ACCOUNT_UNAVAILABLE.to_string(),
                });
            }
            if crate::capability::misc::is_multi_account_login_available(
                None,
                Some(&data_dir_for_db),
            ) {
                if let Some(aid) = req_account {
                    let is_sub_cli = db
                        .get_provider_account(aid)
                        .ok()
                        .and_then(|a| {
                            a.get("authMode")
                                .and_then(Value::as_str)
                                .map(|m| m == "subscription_cli")
                        })
                        .unwrap_or(true);
                    if is_sub_cli {
                        let probes =
                            crate::provider_secrets_store::read_probes_map(&data_dir_for_db);
                        let Some(probe) = probes.get(aid) else {
                            return Err(DbError::Conflict {
                                code: "account_identity_unverified",
                                message: "This account identity has not been verified yet"
                                    .to_string(),
                            });
                        };
                        if probe.isolation_status.as_deref() == Some("unsupported")
                            || probe.effective_verification_state() == "unsupported"
                        {
                            return Err(DbError::Conflict {
                                code: "account_multi_login_unsupported",
                                message:
                                    "This account does not support isolated multi-account execution"
                                        .to_string(),
                            });
                        }
                        match probe.effective_verification_state() {
                            "needs_login" => {
                                return Err(DbError::Conflict {
                                    code: "account_login_required",
                                    message: "This account requires login before starting a turn"
                                        .to_string(),
                                });
                            }
                            "verified" => {}
                            _ => {
                                return Err(DbError::Conflict {
                                    code: "account_identity_unverified",
                                    message: "This account identity is not verified yet"
                                        .to_string(),
                                });
                            }
                        }
                    }
                    let allow_concurrent =
                        crate::providers::account_capabilities_for_provider_id(req_provider)
                            .supports_concurrent_multi_account();
                    match state_for_concurrency.try_reserve_active_account_turn(
                        req_provider,
                        &sid_c,
                        aid,
                        allow_concurrent,
                    ) {
                        Ok(reservation) => {
                            if let Ok(mut slot) = reserved_account_turn_db.lock() {
                                *slot = Some(reservation);
                            }
                        }
                        Err(crate::routes_batch3::AccountTurnReserveError::ConcurrentUnsupported) => {
                            return Err(DbError::Conflict {
                                code: "account_concurrent_unsupported",
                                message: "This provider does not support concurrent execution across different accounts"
                                    .to_string(),
                            });
                        }
                        Err(crate::routes_batch3::AccountTurnReserveError::LogoutInProgress) => {
                            return Err(DbError::Conflict {
                                code: "account_switch_blocked",
                                message: "Account logout is currently in progress".to_string(),
                            });
                        }
                    }
                } else {
                    let lower_prov = req_provider.trim().to_ascii_lowercase();
                    let norm_prov = af_desk_db::normalize_provider_id(&lower_prov);
                    let enabled_count = db
                        .list_provider_accounts()?
                        .into_iter()
                        .filter(|acc| {
                            acc.get("enabled").and_then(Value::as_bool) == Some(true)
                                && acc["archivedAt"].is_null()
                                && acc.get("providerKind").and_then(Value::as_str).is_some_and(
                                    |k| {
                                        let lk = k.trim().to_ascii_lowercase();
                                        af_desk_db::normalize_provider_id(&lk) == norm_prov
                                    },
                                )
                        })
                        .count();
                    if enabled_count >= 2 {
                        return Err(DbError::Conflict {
                            code: "account_selection_required",
                            message: "Multiple accounts are configured; select an account before starting a turn"
                                .to_string(),
                        });
                    }
                }
            }
            if session_violates_agy_read_only(
                db,
                &data_dir_for_db,
                &current,
                selection.as_ref().map(|s| s.provider.as_str()),
            ) {
                return Err(agy_ro_conflict_err());
            }
            let grants = match granted {
                Some(grant) => (Some(grant.turn_guard()), Some(grant)),
                None => ungranted_role_turn(
                    db,
                    host_mode,
                    &current.role,
                    current.project_id.as_deref(),
                    mint_user_grant,
                )?,
            };
            if matches!(act.as_str(), "messages" | "steer")
                && send_now_mid_for_db.is_none()
                && let Some(text) = team_command_text(req_provider, &body, &act)?
                && side_chat_delivery_for_db.is_none()
                && let Some(project_id) = team_project(&current, &data_dir_for_db)
                && (origin == TurnOrigin::Owner || grants.1.as_ref().is_some_and(|g| g.provenance() == WakeProvenance::User))
            {
                let effort = match selection.as_ref() {
                    Some(sel) => sel.effort.clone().or_else(|| {
                        current.effort.clone().filter(|_| !sel.clear_effort
                            && current.provider == sel.provider && current.model.as_ref() == Some(&sel.model))
                    }),
                    None => match &effort_patch {
                        af_desk_db::write_sessions::TurnEffortPatch::Unchanged => current.effort.clone(),
                        af_desk_db::write_sessions::TurnEffortPatch::Clear => None,
                        af_desk_db::write_sessions::TurnEffortPatch::Set(eff) => Some(eff.clone()),
                    },
                };
                team_command = Some(PmTeamCommand {
                    project_id: project_id.clone(),
                    provider: req_provider.to_owned(),
                    model: req_model.filter(|m| !m.trim().is_empty()).unwrap_or("default").to_owned(),
                    effort,
                    account: fallback_req_account.or(effective_account),
                    text,
                });
                if db.session_has_client_message(&sid_c, &body)? {
                    pending_rotation_commit = None;
                }
            }
            grants
        };
        let pending_recall_audit = if !is_control {
            match crate::conversation_recall::validate_and_prepare_session_message_quotes_on_db(
                db,
                &data_dir_for_db,
                &actor_for_db,
                &recall_scope_for_db,
                &sid_c,
                &mut body,
            ) {
                Ok(pending_audit) => pending_audit,
                Err(recall_err) => return Ok(Err(recall_err)),
            }
        } else {
            None
        };
        if !is_control && send_now_mid_for_db.is_none() && side_chat_delivery_for_db.is_none() {
            let text = af_desk_db::write_sessions::extract_message_text(&body);
            let attachments = af_desk_db::write_sessions::extract_message_attachments(&body);
            if text.trim().is_empty() && attachments.is_empty() {
                return Err(DbError::InvalidInput {
                    code: "empty_message",
                    message: "Message text or attachment is required".to_string(),
                });
            }
        }
        if let Some((fallback_id, expected_ver, has_prior_turns)) = pending_rotation_commit {
            let swapped = db.compare_and_swap_session_account_for_rotation(
                &sid_c,
                expected_ver,
                &fallback_id,
                has_prior_turns.then_some("pending"),
            )?;
            if swapped.is_none() {
                return Err(DbError::Conflict {
                    code: "account_switch_conflict",
                    message: "Session account changed concurrently".to_string(),
                });
            }
        }
        if let Some(command) = team_command {
            let auto_approve = is_owner
                || actor_for_db == crate::http_primitives::SCOPE_MOBILE_STANDARD
                || turn_grant.as_ref().is_some_and(WakeGrant::may_start_sessions);
            let val = command.record(
                db, &sid_c, &body, auto_approve, role_guard.as_ref(), TeamCommandSource::Message(sender_device_for_db.as_ref()),
            )?;
            return Ok(Ok((val, None, Vec::new(), None)));
        }
        let calls_bot = !is_control
            && selection.is_some()
            && crate::session_runner::calls_a_bot(db, &body)?;
        let resolved_attachments = if !is_control {
            resolve_and_assign_body_attachments_on_db(
                &mut body,
                &data_dir_for_db,
                db,
                pending.files_mut(),
            )
            .map_err(attachment_error_to_db_error)?
        } else {
            Vec::new()
        };
        let prepared_artifacts = if !is_control {
            pending.prepare_artifact_registrations(&data_dir_for_db)
        } else {
            Vec::new()
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        let models = (selection.as_ref(), &effort_patch, &service_tier_patch);
        let prov_key = crate::policy_shadow::last_turn_provenance_key(&sid_c);
        let has_prompt = extract_prompt_text(&body).is_some();
        let last_prov_val = (!is_control && has_prompt).then(|| turn_provenance.encode());
        let mut record_last_prov_on_tx =
            |tx: &af_desk_db::rusqlite::Connection, resp: &Value| -> Result<(), DbError> {
                if resp.get("status").and_then(Value::as_str) == Some("running")
                    && let Some(value) = last_prov_val.as_deref()
                {
                    af_desk_db::write::set_policy_flag_on_tx(tx, &prov_key, value, now_ms)?;
                }
                Ok(())
            };
        let mut claimed_queued: Option<QueuedMessageClaim> = None;
        let turn_append_res = if let Some(mid) = send_now_mid_for_db.as_deref() {
            let narrow = |previous: &str| {
                crate::policy_shadow::narrow_encoded_turn_provenance(previous, turn_provenance)
            };
            let prior = af_desk_db::write_sessions::PriorFlagNarrow {
                key: &prov_key,
                narrow: &narrow,
            };
            let mut register_on_tx =
                |tx: &af_desk_db::rusqlite::Connection, resp: &Value| -> Result<(), DbError> {
                    record_last_prov_on_tx(tx, resp)?;
                    if !is_control
                        && resp.get("status").and_then(Value::as_str) == Some("running")
                        && (clear_auto_pause || origin == TurnOrigin::Owner)
                    {
                        af_desk_db::pm_swarm::work::clear_auto_pause_for_session_on_conn(
                            tx, &sid_c,
                        )?;
                    }
                    if is_control || prepared_artifacts.is_empty() {
                        return Ok(());
                    }
                    let project_id: Option<String> = tx
                        .query_row(
                            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                            [&sid_c],
                            |r| r.get(0),
                        )
                        .ok()
                        .flatten();
                    let thread_id = resp
                        .get("threadId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty());
                    let item_id = resp
                        .get("itemId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty());
                    register_saved_attachments_as_artifacts_on_tx(
                        tx,
                        project_id.as_deref(),
                        Some(&sid_c),
                        thread_id,
                        item_id,
                        &prepared_artifacts,
                        now_ms,
                    )
                };
            db.append_session_turn_sending_queued_message_with_tier_on_tx(
                &sid_c,
                (&act, mid),
                &body,
                models,
                (role_guard.as_ref(), &prior, calls_bot),
                af_desk_db::write_sessions::SessionTurnHooks {
                    on_tx: Some(&mut register_on_tx),
                    publish: Some(&mut || pending.publish()),
                },
                (origin, is_owner, sender_device_for_db.as_ref()),
            )
            .map(|(v, popped, remaining)| {
                claimed_queued = Some((popped, remaining));
                v
            })
        } else if !is_control && (pending.has_uploads() || has_prompt) {
            let narrow = |previous: &str| {
                crate::policy_shadow::narrow_encoded_turn_provenance(previous, turn_provenance)
            };
            let prior = af_desk_db::write_sessions::PriorFlagNarrow {
                key: &prov_key,
                narrow: &narrow,
            };
            if let Some(ref meta) = side_chat_delivery_for_db {
                db.append_session_turn_from_side_chat_on_tx(
                    &sid_c,
                    &body,
                    role_guard.as_ref(),
                    &prior,
                    meta,
                    af_desk_db::write_sessions::SessionTurnHooks {
                        on_tx: Some(&mut record_last_prov_on_tx),
                        publish: None,
                    },
                )
            } else {
                let mut register_on_tx =
                    |tx: &af_desk_db::rusqlite::Connection, resp: &Value| -> Result<(), DbError> {
                        record_last_prov_on_tx(tx, resp)?;
                        if !is_control
                            && resp.get("status").and_then(Value::as_str) == Some("running")
                            && (clear_auto_pause || origin == TurnOrigin::Owner)
                        {
                            af_desk_db::pm_swarm::work::clear_auto_pause_for_session_on_conn(
                                tx, &sid_c,
                            )?;
                        }
                        if prepared_artifacts.is_empty() {
                            return Ok(());
                        }
                        let project_id: Option<String> = tx
                            .query_row(
                                "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                                [&sid_c],
                                |r| r.get(0),
                            )
                            .ok()
                            .flatten();
                        let thread_id = resp
                            .get("threadId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty());
                        let item_id = resp
                            .get("itemId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty());
                        register_saved_attachments_as_artifacts_on_tx(
                            tx,
                            project_id.as_deref(),
                            Some(&sid_c),
                            thread_id,
                            item_id,
                            &prepared_artifacts,
                            now_ms,
                        )
                    };
                db.append_session_turn_with_sender_and_tier_on_tx(
                    &sid_c,
                    &act,
                    &body,
                    models,
                    (role_guard.as_ref(), &prior, calls_bot),
                    af_desk_db::write_sessions::SessionTurnHooks {
                        on_tx: Some(&mut register_on_tx),
                        publish: Some(&mut || pending.publish()),
                    },
                    (origin, is_owner, sender_device_for_db.as_ref()),
                )
            }
        } else {
            db.append_session_turn_guarded_with_tier(
                &sid_c,
                &act,
                &body,
                models,
                role_guard.as_ref(),
                origin,
            )
        };
        let val = match turn_append_res {
            Ok(v) => v,
            Err(DbError::Conflict {
                code: af_desk_db::conversation_recall::ERR_IDEMPOTENCY_KEY_CONFLICT,
                message,
            }) => {
                crate::conversation_recall::record_idempotency_conflict_deny_on_db(
                    db,
                    &actor_for_db,
                    &sid_c,
                    &body,
                );
                return Err(DbError::Conflict {
                    code: af_desk_db::conversation_recall::ERR_IDEMPOTENCY_KEY_CONFLICT,
                    message,
                });
            }
            Err(err) => return Err(err),
        };
        let saved_attachments = pending.finish();
        let is_duplicate = val.get("duplicate").and_then(Value::as_bool) == Some(true);
        if !is_control
            && !is_duplicate
            && val["status"] == "running"
            && !calls_bot
            && let Some(picked) = selection.as_ref().filter(|s| s.picks_host_login())
        {
            let _ = db.use_picked_host_login(&sid_c, &picked.provider);
        }
        if !is_duplicate && let Some(ref audit) = pending_recall_audit {
            audit.record_allow(db, &sid_c);
        }
        if metrics_enabled
            && origin == TurnOrigin::Owner
            && !is_control
            && !is_duplicate
            && let Some(item_id) = val.get("itemId").and_then(Value::as_str)
            && let Some(text) = extract_prompt_text(&body)
        {
            crate::decision_metrics::record_session_selection(
                db,
                metrics_enabled,
                &sid_c,
                item_id,
                &text,
            );
        }
        if !is_duplicate
            && !matches!(act.as_str(), "interrupt" | "stop" | "compact")
            && let Some(prompt) = extract_prompt_text(&body)
        {
            let session = db.get_session(&sid_c)?;
            let attachments = if !resolved_attachments.is_empty() {
                resolved_attachments
            } else if saved_attachments.is_empty() {
                rehydrate_saved_attachments_from_body_checked(&body, &data_dir_for_db, Some(db))
                    .map_err(|err| DbError::Conflict {
                        code: err.code,
                        message: err.message,
                    })?
            } else {
                saved_attachments
            };
            let thread_id = val
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or(&sid_c)
                .to_string();
            let turn_id = val
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let turn_wake = turn_grant.map(|grant| TurnWake {
                user_turn_id: grant.user_turn_id(&turn_id).to_string(),
                grant,
            });
            let mut val = val;
            if crate::approved_recall::turn_action_plans_recall(&act, origin) {
                let planned_memory_ids = crate::approved_recall::plan_new_session_recall_on_db(
                    db,
                    &data_dir_for_db,
                    &crate::approved_recall::NewSessionRecallRequest {
                        actor: &actor_for_db,
                        session_id: &sid_c,
                        turn_id: &turn_id,
                        direct_owner_launch: crate::approved_recall::body_is_direct_owner_launch(
                            &body,
                        ),
                        exclude_memory_ids: &crate::approved_recall::exclude_memory_ids_from_body(
                            &body,
                        ),
                        quoted_sources: &crate::approved_recall::quoted_sources_from_body(&body),
                        scope: &recall_scope_for_db,
                    },
                );
                if !planned_memory_ids.is_empty() {
                    val["plannedMemoryIds"] = json!(planned_memory_ids);
                }
            }
            let did_interrupt_queued = interrupts_queued
                && val.get("status").and_then(Value::as_str) != Some("queued");
            Ok(Ok((
                val,
                Some((session, thread_id, turn_id, prompt, attachments, turn_wake)),
                if did_interrupt_queued {
                    cancelled_turn_ids
                } else {
                    Vec::new()
                },
                claimed_queued,
            )))
        } else {
            let mut val = val;
            if is_duplicate
                && origin == TurnOrigin::Owner
                && let Some(turn_id) = val.get("turnId").and_then(Value::as_str)
            {
                let planned = crate::approved_recall::planned_memory_ids_on_db(
                    db,
                    &data_dir_for_db,
                    &recall_scope_for_db,
                    &sid_c,
                    turn_id,
                );
                if !planned.is_empty() {
                    val["plannedMemoryIds"] = json!(planned);
                }
            }
            let did_interrupt_queued = !is_duplicate
                && interrupts_queued
                && val.get("status").and_then(Value::as_str) != Some("queued");
            if is_control && did_interrupt_queued {
                crate::held_queue::clear_provenance_for_turn_ids(db, &sid_c, &cancelled_turn_ids)?;
            }
            Ok(Ok((
                val,
                None,
                if did_interrupt_queued {
                    cancelled_turn_ids
                } else {
                    Vec::new()
                },
                claimed_queued,
            )))
        }
    })
    .await;
    if is_stop {
        let cancelled = crate::session_runner::stop_active_turn(env.state, &sid);
        *env.stop_request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = StopRequest::Asked(cancelled);
        let _ = env
            .state
            .secret_requests
            .cancel_pending_for_session(env.db, env.realtime, &sid, "agent_stopped")
            .await;
    }
    let (mut val, spawn_info, cancelled_turn_ids, claimed_queued) = match recorded {
        Ok(Ok(pair)) => pair,
        Ok(Err(recall_err)) => {
            if let Some(res) = reserved_account_turn.lock().ok().and_then(|mut g| g.take()) {
                env.state.rollback_active_account_turn_reservation(res);
            }
            return Err(SessionTurnDispatchError::Recall(recall_err));
        }
        Err(db_err) => {
            if let Some(res) = reserved_account_turn.lock().ok().and_then(|mut g| g.take()) {
                env.state.rollback_active_account_turn_reservation(res);
            }
            return Err(SessionTurnDispatchError::Db(db_err));
        }
    };
    if spawn_info.is_none()
        && let Some(res) = reserved_account_turn.lock().ok().and_then(|mut g| g.take())
    {
        env.state.rollback_active_account_turn_reservation(res);
    }
    if action == "compact"
        && compact_already_pending
        && val.get("duplicate").and_then(Value::as_bool) != Some(true)
    {
        stopped_a_turn = cancel_active_turn(env.state, &sid);
    }
    if val.get("duplicate").and_then(Value::as_bool) != Some(true) {
        if !cancelled_turn_ids.is_empty() {
            crate::held_queue::remove_queued_turn_wakes(env.state, &sid, &cancelled_turn_ids);
        }
        if action == "compact" {
            crate::session_runner::invalidate_session_turn_context(&sid);
            let receipt_dir = env.data_dir.to_path_buf();
            let receipt_sid = sid.clone();
            let reset_res = tokio::task::spawn_blocking(move || {
                crate::agent_instructions::reset_session_skill_receipts(
                    &receipt_dir,
                    &receipt_sid,
                    "manual_compact",
                )
            })
            .await;
            match reset_res {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => {
                    eprintln!("session skill receipt reset failed on /compact for {sid}: {err}");
                }
                Err(err) => {
                    eprintln!(
                        "session skill receipt reset task failed on /compact for {sid}: {err}"
                    );
                }
            }
            if !crate::work_items::is_class_b_work_items_disabled() {
                let sid_compact = sid.clone();
                let _ = run_db(env.db, move |db| {
                    crate::work_items::mark_session_compacted(db, &sid_compact, "manual_compact");
                    Ok(())
                })
                .await;
            }
        }
        sync_db_events_and_notify(env.db, env.realtime).await;
        crate::completion_checks::abort_running_checks_if_stopped(env.db, env.state).await;
        if action == "compact" && stopped_a_turn {
            crate::session_runner::drain_next_queued_turn(
                env.db,
                env.state,
                env.realtime,
                env.data_dir,
                &sid,
            )
            .await;
        }
    } else if claimed_queued.is_some() {
        sync_db_events_and_notify(env.db, env.realtime).await;
    }
    if action == "messages" && val.get("duplicate").and_then(Value::as_bool) != Some(true) {
        let team_command = val.get("teamCommand").and_then(Value::as_bool) == Some(true);
        if team_command || origin == TurnOrigin::Owner {
            crate::session_runner::clear_idle_team_turn_dirs(env.db, env.state, env.data_dir, &sid)
                .await;
        }
        if team_command && let Some(host) = env.state.work_tasks_host.get() {
            host.nudge();
        }
    }
    if let Some((session, thread_id, turn_id, prompt, attachments, turn_wake)) = spawn_info {
        crate::session_runner::spawn_session_turn_with_provenance(
            SpawnTurnParams {
                db: Arc::clone(env.db),
                state: Arc::clone(env.state),
                realtime: Arc::clone(env.realtime),
                data_dir: env.data_dir.to_path_buf(),
                session,
                thread_id,
                turn_id,
                prompt,
                attachments,
                is_queued_recovery: false,
                turn_wake,
            },
            turn_provenance,
        );
    }
    if action == "compact"
        && let Some(obj) = val.as_object_mut()
    {
        obj.remove("duplicate");
    }
    Ok((val, claimed_queued))
}

async fn handle_stop_check(
    ctx: &Batch3Context<'_>,
    sid: &str,
    b1: &crate::batch1_context::Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let lookup = sid.to_string();
    if let Err(err) = run_db(ctx.db, move |db| db.get_session(&lookup).map(|_| ())).await {
        return db_error_response(err, b1);
    }
    match crate::session_cli_process::check_stop(ctx.db, sid).await {
        Ok(stop) => {
            let mut body = json!({ "ok": true, "sessionId": sid, "stopping": stop.is_stopping() });
            stop.describe(&mut body);
            json_response_opts(StatusCode::OK, &body, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, b1),
    }
}

fn action_interrupts_queued_turns(action: &str, body: &Value) -> bool {
    match action {
        "interrupt" | "stop" | "message" | "send" | "respond" => true,
        "messages" => body
            .get("whenBusy")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|v| v.eq_ignore_ascii_case("interrupt")),
        _ => false,
    }
}

fn ungranted_role_turn(
    db: &DeskDb,
    host_mode: crate::config::HostMode,
    role: &str,
    project_id: Option<&str>,
    mint_user_grant: bool,
) -> Result<(Option<RoleTurnGuard>, Option<WakeGrant>), DbError> {
    if mint_user_grant && let Some(target) = RoleTarget::from_session(role, project_id) {
        let grant = authorize_role_wake_with_host_mode(
            db,
            host_mode,
            target,
            WakeProvenance::User,
            WakeOrigin::Direct,
        )?;
        return Ok((Some(grant.turn_guard()), Some(grant)));
    }
    Ok((
        authorize_session_turn_with_host_mode(db, host_mode, role, project_id)?,
        None,
    ))
}

fn find_last_user_prompt(
    db: &DeskDb,
    session_id: &str,
    data_dir: &Path,
) -> Result<(crate::restart_resume::ResumeInput, Option<String>), DbError> {
    let mut messages = db.list_items(session_id)?;
    let leftovers = db.archived_leftover_turn_ids(session_id)?;
    let received_last = messages
        .iter()
        .filter(|rec| rec.item.get("kind").and_then(Value::as_str) == Some("user_message"))
        .map(|rec| rec.created_at.clone())
        .max();
    messages.retain(|rec| {
        rec.item.get("kind").and_then(Value::as_str) == Some("user_message")
            && !leftovers.contains(&rec.turn_id)
    });
    for rec in messages.iter().rev() {
        let attachments =
            rehydrate_saved_attachments_from_body_checked(&rec.item, data_dir, Some(db)).map_err(
                |err| DbError::Conflict {
                    code: err.code,
                    message: err.message,
                },
            )?;
        if let Some(prompt) = extract_prompt_text(&rec.item) {
            let sender = crate::policy_shadow::message_sender_db(
                db,
                session_id,
                &rec.turn_id,
                received_last.as_ref() == Some(&rec.created_at),
            );
            return Ok(((prompt, attachments, sender), Some(rec.turn_id.clone())));
        }
    }
    Ok((
        (
            "Continue the previous task.".to_string(),
            Vec::new(),
            crate::policy_shadow::get_last_turn_provenance_db(db, session_id)
                .unwrap_or_else(crate::policy_shadow::TurnProvenance::narrowest),
        ),
        None,
    ))
}

#[derive(Clone, Copy)]
struct RoleSessionStart<'a> {
    replacing: Option<&'a [String]>,
    is_write_request: bool,
    initiator: af_desk_db::UsageInitiatorKind,
}

fn ensure_role_session_with_enabled_provider(
    db: &DeskDb,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    body: &Value,
    start: RoleSessionStart<'_>,
) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
    let RoleSessionStart {
        replacing,
        is_write_request,
        initiator,
    } = start;
    if replacing.is_none() && db.active_role_session_id(role, project_id)?.is_some() {
        let (session, seq, archived) =
            db.ensure_role_session_with_archived(role, project_id, false, body, initiator)?;
        if is_write_request
            && let Ok(resolved_provider) =
                crate::providers::SupportedProvider::from_id(&session.provider)
            && !crate::providers::read_only_supported(Some(data_dir), resolved_provider)
        {
            return Err(agy_ro_conflict_err());
        }
        return Ok((session, seq, archived));
    }
    let resolved =
        resolve_session_body_with_enabled_provider(db, data_dir, role, project_id, None, body)?;
    if crate::providers::is_agy_read_only_resolved_session_body_with_default_role(
        data_dir, &resolved, role,
    ) {
        return Err(agy_ro_conflict_err());
    }
    match replacing {
        Some(held) => db.replace_held_role_sessions(role, project_id, held, &resolved, initiator),
        None => db.ensure_role_session_with_archived(role, project_id, false, &resolved, initiator),
    }
}

struct RouteRoleWakePort<'a, 'b> {
    ctx: &'a Batch3Context<'b>,
}

impl RoleWakePort for RouteRoleWakePort<'_, '_> {
    type Error = SessionTurnDispatchError;

    fn is_role_session_archived_error(err: &Self::Error) -> bool {
        matches!(
            err,
            SessionTurnDispatchError::Db(DbError::Conflict {
                code: "role_session_archived",
                ..
            })
        )
    }

    fn wake_error_pair(err: &Self::Error) -> Option<(String, String)> {
        Some(dispatch_error_pair_ref(err))
    }

    fn ensure_role_session(
        &self,
        target: &RoleTarget,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send {
        let db = self.ctx.db;
        let data_dir = self.ctx.data_dir.to_path_buf();
        let role = target.role();
        let project_id = target.project_id().map(str::to_string);
        let initiator = af_desk_db::UsageInitiatorKind::from_grant(
            crate::policy_shadow::elevation_grant_for_actor(self.ctx.actor),
        );
        async move {
            let (session, _, _) = run_db(db, move |db| {
                ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    role,
                    project_id.as_deref(),
                    &json!({}),
                    RoleSessionStart {
                        replacing: None,
                        is_write_request: true,
                        initiator,
                    },
                )
            })
            .await?;
            Ok(session.id)
        }
    }

    fn deliver_wake(
        &self,
        session_id: String,
        grant: &WakeGrant,
        body: Value,
    ) -> impl Future<Output = Result<Value, Self::Error>> + Send {
        let ctx = self.ctx;
        let grant = grant.clone();
        let origin = wake_turn_origin(grant.provenance());
        async move { dispatch_granted_role_turn(ctx, session_id, &grant, body, origin).await }
    }

    fn host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.ctx.host_state.current_mode()
    }

    fn provider_update(&self) -> Option<&crate::provider_update::ProviderUpdateManager> {
        Some(&self.ctx.state.env.provider_update)
    }
}

fn wake_turn_origin(provenance: WakeProvenance) -> TurnOrigin {
    match provenance {
        WakeProvenance::User => TurnOrigin::Owner,
        WakeProvenance::TransitionNotice | WakeProvenance::Relay | WakeProvenance::TaskChange => {
            TurnOrigin::Host
        }
    }
}

pub struct EnvRoleWakePort {
    pub db: Arc<DeskDb>,
    pub state: Arc<crate::session_state::SessionRuntimeState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

impl HomeWakePort for EnvRoleWakePort {
    fn orchestration(&self) -> &crate::orchestration::fleet_runtime::OrchestrationRuntime {
        self.state.orchestration()
    }

    fn session_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.state.session_lock(session_id)
    }

    fn relay_to_pm<'a>(
        &'a self,
        parent: &'a TurnWake,
        home_session: String,
        project_id: String,
        message: String,
    ) -> HomeRelayFuture<'a> {
        Box::pin(async move {
            relay_to_existing_pm(self, &self.db, parent, home_session, project_id, message)
                .await
                .map_err(dispatch_error_pair)
        })
    }
}

pub(crate) struct RouteSessionInbox;

impl SessionInboxHost for RouteSessionInbox {
    fn home_wake_port(
        &self,
        state: &Arc<crate::session_state::SessionRuntimeState>,
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        data_dir: &Path,
    ) -> Box<dyn HomeWakePort> {
        Box::new(EnvRoleWakePort {
            db: Arc::clone(db),
            state: Arc::clone(state),
            realtime: Arc::clone(realtime),
            data_dir: data_dir.to_owned(),
        })
    }

    fn deliver_user_message<'a>(
        &'a self,
        state: &'a Arc<crate::session_state::SessionRuntimeState>,
        db: &'a Arc<DeskDb>,
        realtime: &'a Arc<Batch4State>,
        data_dir: &'a Path,
        session_id: &'a str,
        message: &'a str,
    ) -> crate::orchestration::role_wake::InboxDeliveryFuture<'a> {
        Box::pin(deliver_user_message_to_session(
            db, state, realtime, data_dir, session_id, message,
        ))
    }
}

type BoxedPmTurnFuture<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Option<Box<dyn crate::session_runner::PmTurnHandle>>>
            + Send
            + 'a,
    >,
>;

pub fn start_boxed_pm_turn<'a>(
    state: &'a Arc<crate::session_state::SessionRuntimeState>,
    db: &'a Arc<DeskDb>,
    realtime: &'a Arc<Batch4State>,
    data_dir: &'a Path,
    spec: crate::role_turn_types::PmTurnSpec<'a>,
) -> BoxedPmTurnFuture<'a> {
    Box::pin(async move {
        crate::orchestration::pm_runtime::start_pm_turn_mcp(
            db,
            state,
            realtime,
            data_dir,
            spec,
            &RouteSessionInbox,
        )
        .await
        .map(|turn| Box::new(turn) as Box<dyn crate::session_runner::PmTurnHandle>)
    })
}

impl RoleWakePort for EnvRoleWakePort {
    type Error = SessionTurnDispatchError;

    fn is_role_session_archived_error(err: &Self::Error) -> bool {
        matches!(
            err,
            SessionTurnDispatchError::Db(DbError::Conflict {
                code: "role_session_archived",
                ..
            })
        )
    }

    fn wake_error_pair(err: &Self::Error) -> Option<(String, String)> {
        Some(dispatch_error_pair_ref(err))
    }

    fn notify_db_changed(&self) {
        self.realtime.notify_db_changed();
    }

    fn host_mode(&self) -> af_protocol::host_mode::HostMode {
        self.state.current_host_mode()
    }

    fn provider_update(&self) -> Option<&crate::provider_update::ProviderUpdateManager> {
        Some(&self.state.env.provider_update)
    }

    fn ensure_role_session(
        &self,
        target: &RoleTarget,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send {
        let db = Arc::clone(&self.db);
        let data_dir = self.data_dir.clone();
        let role = target.role();
        let project_id = target.project_id().map(str::to_string);
        async move {
            let (session, _, _) = run_db(&db, move |db| {
                ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    role,
                    project_id.as_deref(),
                    &json!({}),
                    RoleSessionStart {
                        replacing: None,
                        is_write_request: true,
                        initiator: af_desk_db::UsageInitiatorKind::Agent,
                    },
                )
            })
            .await?;
            Ok(session.id)
        }
    }

    fn deliver_wake(
        &self,
        session_id: String,
        grant: &WakeGrant,
        body: Value,
    ) -> impl Future<Output = Result<Value, Self::Error>> + Send {
        let db = Arc::clone(&self.db);
        let state = Arc::clone(&self.state);
        let realtime = Arc::clone(&self.realtime);
        let data_dir = self.data_dir.clone();
        let grant = grant.clone();
        async move {
            let lookup = session_id.clone();
            let check_dir = data_dir.clone();
            let blocked = run_db(&db, move |db| {
                let session = db.get_session(&lookup)?;
                Ok(session_violates_agy_read_only(
                    db, &check_dir, &session, None,
                ))
            })
            .await?;
            if blocked {
                return Err(SessionTurnDispatchError::CapabilityUnavailable);
            }
            let lock = state.session_lock(&session_id);
            let _guard = lock.lock().await;
            let env = TurnDispatchEnv {
                db: &db,
                state: &state,
                realtime: &realtime,
                data_dir: &data_dir,
                actor: "system:role_wake",
                provenance: crate::policy_shadow::TurnProvenance::for_actor("system:role_wake"),
                recall_scope: crate::approved_recall::RecallProjectScope::Unrestricted,
                sender_device: None,
                side_chat_delivery: None,
                stop_request: std::sync::Mutex::new(StopRequest::NotAsked),
            };
            let mut val = dispatch_session_turn_action_locked(
                &env,
                session_id,
                "messages".to_string(),
                body,
                (
                    None,
                    af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                    af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
                ),
                PendingUploads::default(),
                (Some(&grant), false, TurnOrigin::Host),
            )
            .await?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("wake".to_string(), grant.to_json());
            }
            Ok(val)
        }
    }
}

fn user_wake(target: RoleTarget, body: Value) -> WakeRequest {
    WakeRequest {
        target,
        session_id: None,
        provenance: WakeProvenance::User,
        binding_id: None,
        raw_sha256: None,
        shared_turn: false,
        pm_wake_only_failures: false,
        body,
    }
}

async fn wake_response(
    ctx: &Batch3Context<'_>,
    b1: &crate::batch1_context::Batch1Context<'_>,
    request: WakeRequest,
    registry: &Registry,
) -> Response<Full<Bytes>> {
    match wake_role(&RouteRoleWakePort { ctx }, ctx.db, request).await {
        Ok(mut outcome) => {
            if let Some(Value::String(id)) = outcome.delivery.pointer_mut("/wake/projectId") {
                registry.public_id(id);
            }
            json_response_opts(
                StatusCode::OK,
                &outcome.delivery,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => session_turn_error_response(ctx, err, b1),
    }
}

const HOME_ROUTING_KEYS: [&str; 4] = [
    "targetProjectId",
    "targetEpoch",
    "projectName",
    "homeMessageId",
];

fn body_str<'v>(body: &'v Value, key: &str) -> Option<&'v str> {
    body.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn forwarded_home_body(body: &Value) -> Value {
    let mut out = body.clone();
    if let Some(obj) = out.as_object_mut() {
        for key in HOME_ROUTING_KEYS {
            obj.remove(key);
        }
    }
    out
}

fn resolve_target_epoch(
    db: &DeskDb,
    project_id: &str,
    supplied: Option<String>,
) -> Result<String, DbError> {
    if let Some(epoch) = supplied {
        return Ok(epoch);
    }
    db.project_target_epoch(project_id)?
        .ok_or_else(|| DbError::NotFound {
            code: "project_not_found",
            message: "Target project is not registered or has been released.".to_string(),
        })
}

enum HomeRequestPlan {
    Deliver(Box<HomeTargetBinding>, String, String),
    Card(Value),
}

async fn accept_material(
    ctx: &Batch3Context<'_>,
    body: &mut Value,
    target: MaterialSendTarget<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let guard = ctx.as_material_guard();
    match crate::project_materials::verify_material_ref_for_send(&guard, body, target).await? {
        Some(verified) => verified
            .apply(body)
            .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1()))),
        None => Ok(()),
    }
}

async fn accept_session_material(
    ctx: &Batch3Context<'_>,
    body: &mut Value,
    session_id: &str,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let body_project_id = body_str(body, "projectId").map(str::to_string);
    let target = MaterialSendTarget::SessionMessage {
        session_id,
        body_project_id: body_project_id.as_deref(),
    };
    accept_material(ctx, body, target).await
}

async fn handle_home_project_request(
    ctx: &Batch3Context<'_>,
    b1: &crate::batch1_context::Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let mut body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(text) = message_text(&body) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Message content is required",
        );
    };
    let raw_sha256 = raw_message_sha256(text);
    let target_project_id = body_str(&body, "targetProjectId").map(str::to_string);
    let project_name = body_str(&body, "projectName").map(str::to_string);
    if target_project_id.is_none() && project_name.is_none() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "target_required",
            "targetProjectId or projectName is required",
        );
    }
    let material_target = MaterialSendTarget::HomeProjectRequest {
        target_project_id: target_project_id.as_deref(),
        project_name: project_name.as_deref(),
    };
    if let Err(resp) = accept_material(ctx, &mut body, material_target).await {
        return *resp;
    }
    let target_epoch = body_str(&body, "targetEpoch").map(str::to_string);
    let home_message_id = body_str(&body, "homeMessageId").map_or_else(new_uuid, str::to_string);
    let request_id = body_str(&body, "requestId").map_or_else(new_uuid, str::to_string);
    let sha = raw_sha256.clone();
    let scope = crate::mobile_project_guard::read_scope(&b1.recall_scope);
    let planned = run_db(ctx.db, move |db| {
        let registry = Registry::aliases(db)?;
        let resolution = match target_project_id {
            Some(mut project_id) => {
                registry.storage_id(&mut project_id);
                let epoch = resolve_target_epoch(db, &project_id, target_epoch)?;
                TargetResolution::Exact(TargetCandidate {
                    project_id,
                    name: String::new(),
                    target_epoch: epoch,
                })
            }
            None => resolve_named_target(db, project_name.as_deref().unwrap_or_default(), |id| {
                scope.allows(Some(id), &registry)
            })?,
        };
        match resolution {
            TargetResolution::Exact(target) => {
                let project_id = target.project_id.clone();
                let mut public_id = project_id.clone();
                registry.public_id(&mut public_id);
                db.create_home_target_binding(NewHomeTargetBinding {
                    home_message_id,
                    request_id,
                    raw_sha256: sha,
                    target: Some((target.project_id, target.target_epoch)),
                    candidates: Vec::new(),
                })
                .map(|binding| HomeRequestPlan::Deliver(Box::new(binding), project_id, public_id))
            }
            TargetResolution::Ambiguous {
                reason,
                mut candidates,
            } => {
                let binding = db.create_home_target_binding(NewHomeTargetBinding {
                    home_message_id,
                    request_id,
                    raw_sha256: sha,
                    target: None,
                    candidates: if reason == AmbiguityReason::MultipleMatches {
                        candidates.iter().map(|c| c.project_id.clone()).collect()
                    } else {
                        Vec::new()
                    },
                })?;
                for candidate in &mut candidates {
                    registry.public_id(&mut candidate.project_id);
                }
                Ok(HomeRequestPlan::Card(ambiguous_target_card(
                    &binding,
                    reason,
                    &candidates,
                )))
            }
        }
    })
    .await;
    match planned {
        Ok(HomeRequestPlan::Deliver(binding, project_id, public_id)) => {
            let body = forwarded_home_body(&body);
            deliver_home_binding(ctx, b1, *binding, project_id, public_id, raw_sha256, body).await
        }
        Ok(HomeRequestPlan::Card(card)) => {
            json_response_opts(StatusCode::OK, &card, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, b1),
    }
}

async fn handle_home_project_confirm(
    ctx: &Batch3Context<'_>,
    b1: &crate::batch1_context::Batch1Context<'_>,
    binding_id: String,
) -> Response<Full<Bytes>> {
    let mut body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(text) = message_text(&body) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Message content is required",
        );
    };
    let raw_sha256 = raw_message_sha256(text);
    let Some(project_id) = body_str(&body, "targetProjectId").map(str::to_string) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "target_required",
            "targetProjectId is required",
        );
    };
    let material_target = MaterialSendTarget::HomeProjectRequest {
        target_project_id: Some(&project_id),
        project_name: None,
    };
    if let Err(resp) = accept_material(ctx, &mut body, material_target).await {
        return *resp;
    }
    let target_epoch = body_str(&body, "targetEpoch").map(str::to_string);
    let sha = raw_sha256.clone();
    let host_mode_confirm = ctx.host_state.current_mode();
    let confirmed = run_db(ctx.db, move |db| {
        if let Err(reason) =
            crate::policy_shadow::enforce_stop_policy(db, host_mode_confirm, false, false)
        {
            return Err(crate::policy_shadow::stop_deny_db_error(reason));
        }
        let pending = db.get_home_target_binding(&binding_id)?;
        if pending.is_some_and(|binding| binding.raw_sha256 != sha) {
            return Err(DbError::Conflict {
                code: "raw_sha256_mismatch",
                message: "Confirmation text differs from the original home message.".to_string(),
            });
        }
        let mut project_id = project_id;
        let registry = Registry::aliases(db)?;
        registry.storage_id(&mut project_id);
        let epoch = resolve_target_epoch(db, &project_id, target_epoch)?;
        let binding = db.confirm_home_target_binding(&binding_id, &project_id, &epoch)?;
        let mut public_id = project_id.clone();
        registry.public_id(&mut public_id);
        Ok((binding, project_id, public_id))
    })
    .await;
    match confirmed {
        Ok((binding, target_id, public_id)) => {
            let body = forwarded_home_body(&body);
            deliver_home_binding(ctx, b1, binding, target_id, public_id, raw_sha256, body).await
        }
        Err(err) => db_error_response(err, b1),
    }
}

async fn deliver_home_binding(
    ctx: &Batch3Context<'_>,
    b1: &crate::batch1_context::Batch1Context<'_>,
    binding: HomeTargetBinding,
    project_id: String,
    public_id: String,
    raw_sha256: String,
    body: Value,
) -> Response<Full<Bytes>> {
    let request = WakeRequest {
        target: RoleTarget::Pm(project_id),
        session_id: None,
        provenance: WakeProvenance::User,
        binding_id: Some(binding.binding_id.clone()),
        raw_sha256: Some(raw_sha256),
        shared_turn: false,
        pm_wake_only_failures: false,
        body,
    };
    match wake_role(&RouteRoleWakePort { ctx }, ctx.db, request).await {
        Ok(mut outcome) => {
            let mut wake = outcome.grant.to_json();
            wake["projectId"] = json!(public_id);
            if let Some(id) = outcome.delivery.pointer_mut("/wake/projectId") {
                *id = json!(public_id);
            }
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "kind": "delivered",
                    "bindingId": binding.binding_id,
                    "homeMessageId": binding.home_message_id,
                    "projectId": public_id,
                    "sessionId": outcome.session_id,
                    "wake": wake,
                    "turn": outcome.delivery,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => session_turn_error_response(ctx, err, b1),
    }
}

fn swarm_batch_decision_denial(
    actor: &str,
    mode: crate::config::HostMode,
    owner_message: &'static str,
    require_normal_host_mode: bool,
) -> Option<(StatusCode, &'static str, &'static str)> {
    if !crate::http_primitives::is_owner_approval_actor(actor)
        && actor != crate::http_primitives::SCOPE_MOBILE_STANDARD
    {
        return Some((StatusCode::FORBIDDEN, "owner_required", owner_message));
    }
    match mode {
        crate::config::HostMode::Normal => None,
        crate::config::HostMode::BootHold if !require_normal_host_mode => None,
        crate::config::HostMode::BootHold => Some((
            StatusCode::CONFLICT,
            "host_boot_hold",
            "Host is in boot-hold mode; resume the host before starting new work.",
        )),
        crate::config::HostMode::Quarantine | crate::config::HostMode::Adopting => Some((
            StatusCode::CONFLICT,
            "host_boot_hold",
            "Operation is blocked in current host mode",
        )),
    }
}

async fn authorize_swarm_batch_decision(
    ctx: &Batch3Context<'_>,
    project: &str,
    owner_message: &'static str,
    require_normal_host_mode: bool,
) -> Option<Response<Full<Bytes>>> {
    if ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD {
        let mut id = project.to_string();
        let found = run_db(ctx.db, move |db| {
            Registry::aliases(db)?.storage_id(&mut id);
            db.get_project(&id)
        })
        .await;
        match found {
            Ok(_) => {}
            Err(DbError::NotFound { code, .. }) => {
                let message = format!("No project {project}");
                return Some(ctx.err(StatusCode::NOT_FOUND, code, &message));
            }
            Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
        }
    }
    let mode = ctx.host_state.current_mode();
    let (status, code, message) =
        swarm_batch_decision_denial(ctx.actor, mode, owner_message, require_normal_host_mode)?;
    if code == "host_boot_hold" && mode == crate::config::HostMode::BootHold {
        return Some(crate::boot_hold::boot_hold_response(
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    Some(ctx.err(status, code, message))
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if *method == Method::GET
        && let ["", "projects", project, "swarm", "batches"] =
            path.split('/').collect::<Vec<_>>().as_slice()
    {
        let q = parse_query_map(ctx.raw_query);
        let state_param = q
            .get("state")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let limit = q
            .get("limit")
            .and_then(|raw| raw.trim().parse::<usize>().ok())
            .unwrap_or(50);
        match state_param {
            None | Some("proposed") => {
                let mut id = project.to_string();
                let clamped = af_desk_db::clamp_page_limit(limit);
                let result = run_db(ctx.db, move |db| {
                    Registry::aliases(db)?.storage_id(&mut id);
                    let batches = db
                        .proposed_pm_batches(&id)?
                        .into_iter()
                        .take(clamped)
                        .map(|plan| {
                            let body: Value = serde_json::from_str(&plan.body_json)?;
                            Ok(json!({
                                "batchId": plan.plan_id,
                                "planSha": plan.plan_sha,
                                "state": "proposed",
                                "baseOid": body["baseOid"],
                                "slices": body["slices"]
                            }))
                        })
                        .collect::<Result<Vec<_>, DbError>>()?;
                    Ok((id, batches))
                })
                .await;
                return Some(match result {
                    Ok((id, mut batches)) => {
                        let warnings = crate::orchestration::pm_work_block::PlanWarnings::new(
                            ctx.db,
                            ctx.data_dir,
                            &id,
                        );
                        for batch in &mut batches {
                            let found = warnings.read_stored(&batch["slices"]).await;
                            batch["warnings"] = json!(found);
                        }
                        json_response_opts(
                            StatusCode::OK,
                            &json!({"batches": batches}),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            Some(
                filter @ ("all" | "active" | "partial_failure" | "conflict" | "completed"
                | "rejected"),
            ) => {
                let mut id = project.to_string();
                match run_db(ctx.db, Registry::aliases).await {
                    Ok(registry) => registry.storage_id(&mut id),
                    Err(err) => return Some(db_error_response(err, &b1)),
                }
                let backend = crate::orchestration::pm_runtime::DeskPmBackend::new(
                    Arc::clone(ctx.db),
                    Arc::clone(&ctx.state.session),
                    Arc::clone(ctx.realtime),
                    ctx.data_dir.to_owned(),
                    id,
                    None,
                    &RouteSessionInbox,
                );
                let state_filter = (filter != "all").then(|| filter.to_string());
                let listed = tokio::spawn(async move {
                    backend.list_batches(state_filter.as_deref(), limit).await
                })
                .await
                .unwrap_or_else(|_| {
                    Err(crate::orchestration::pm_mcp::PmToolError::new(
                        "db_error",
                        "Batch list task failed",
                    ))
                });
                return Some(match listed {
                    Ok(result) => {
                        json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => ctx.err(
                        match err.code.as_str() {
                            "project_not_found" => StatusCode::NOT_FOUND,
                            "db_error" => StatusCode::INTERNAL_SERVER_ERROR,
                            _ => StatusCode::CONFLICT,
                        },
                        &err.code,
                        &err.message,
                    ),
                });
            }
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "state must be proposed, all, active, partial_failure, conflict, completed, or rejected",
                ));
            }
        }
    }
    if *method == Method::PATCH
        && let ["", "projects", project, "swarm", "batches", batch] =
            path.split('/').collect::<Vec<_>>().as_slice()
    {
        if let Some(resp) = authorize_swarm_batch_decision(
            ctx,
            project,
            "Only a human owner can revise a batch",
            true,
        )
        .await
        {
            return Some(resp);
        }
        fn sent<'de, D: serde::Deserializer<'de>>(
            value: D,
        ) -> Result<Option<Option<String>>, D::Error> {
            serde::Deserialize::deserialize(value).map(Some)
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct BatchReviseSliceRequest {
            #[serde(rename = "ref")]
            slice_ref: String,
            task: String,
            owned_paths: Vec<String>,
            acceptance_command: String,
            provider: String,
            model: String,
            #[serde(default, deserialize_with = "sent")]
            effort: Option<Option<String>>,
            #[serde(default, deserialize_with = "sent")]
            composition: Option<Option<String>>,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct BatchReviseRequest {
            plan_sha: String,
            base_oid: Option<String>,
            slices: Vec<BatchReviseSliceRequest>,
        }
        let Ok(body) = serde_json::from_slice::<BatchReviseRequest>(ctx.body) else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected planSha, optional baseOid, and slices",
            ));
        };
        let chosen_workflows = body
            .slices
            .iter()
            .filter_map(|slice| {
                let chosen = slice.composition.clone()?;
                Some((slice.slice_ref.trim().to_string(), chosen))
            })
            .collect();
        let effort_not_sent = body
            .slices
            .iter()
            .filter(|slice| slice.effort.is_none())
            .map(|slice| slice.slice_ref.trim().to_string())
            .collect();
        let slices: Vec<crate::orchestration::pm_mcp::PmPlanSlice> = body
            .slices
            .into_iter()
            .map(|slice| crate::orchestration::pm_mcp::PmPlanSlice {
                slice_ref: slice.slice_ref,
                task: slice.task,
                owned_paths: slice.owned_paths,
                acceptance_command: slice.acceptance_command,
                provider: slice.provider,
                model: slice.model,
                effort: slice.effort.flatten(),
                work: crate::orchestration::pm_work_plan::PmWorkFields::default(),
                composition: None,
            })
            .collect();
        let mut id = project.to_string();
        match run_db(ctx.db, Registry::aliases).await {
            Ok(registry) => registry.storage_id(&mut id),
            Err(err) => return Some(db_error_response(err, &b1)),
        }
        let backend = crate::orchestration::pm_runtime::DeskPmBackend::new(
            Arc::clone(ctx.db),
            Arc::clone(&ctx.state.session),
            Arc::clone(ctx.realtime),
            ctx.data_dir.to_owned(),
            id,
            None,
            &RouteSessionInbox,
        );
        let batch_id = batch.to_string();
        let outcome = tokio::spawn(async move {
            backend
                .revise_batch(
                    batch_id,
                    body.plan_sha,
                    body.base_oid,
                    slices,
                    chosen_workflows,
                    effort_not_sent,
                )
                .await
        })
        .await
        .unwrap_or_else(|_| {
            Err(crate::orchestration::pm_mcp::PmToolError::new(
                "db_error",
                "Batch revise task failed",
            ))
        });
        return Some(match outcome {
            Ok(result) => json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp),
            Err(err) => {
                let status = match err.code.as_str() {
                    "plan_not_found" => StatusCode::NOT_FOUND,
                    "invalid_request"
                    | "invalid_params"
                    | "provider_not_selected"
                    | "unknown_provider"
                    | "unsupported_af_coding_provider"
                    | "composition_not_found"
                    | "composition_required"
                    | "composition_invalid"
                    | "composition_needs_managed" => StatusCode::BAD_REQUEST,
                    "estop_active" | "protected_path" => StatusCode::FORBIDDEN,
                    "af_board_unavailable"
                    | "boot_hold_active"
                    | "safe_read_only"
                    | "capability_unavailable"
                    | "scope_measurement_degraded"
                    | crate::orchestration::pm_workflow::CHECK_UNAVAILABLE => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                    "db_error" => StatusCode::INTERNAL_SERVER_ERROR,
                    _ => StatusCode::CONFLICT,
                };
                if let Some(missing) = err.missing.as_deref() {
                    json_response_opts(
                        status,
                        &json!({
                            "error": {
                                "code": err.code,
                                "message": err.message,
                                "missing": missing,
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                } else {
                    ctx.err(status, &err.code, &err.message)
                }
            }
        });
    }
    if *method == Method::GET
        && let ["", "projects", project, "swarm", "batches", batch] =
            path.split('/').collect::<Vec<_>>().as_slice()
    {
        let mut id = project.to_string();
        match run_db(ctx.db, Registry::aliases).await {
            Ok(registry) => registry.storage_id(&mut id),
            Err(err) => return Some(db_error_response(err, &b1)),
        }
        let backend = crate::orchestration::pm_runtime::DeskPmBackend::new(
            Arc::clone(ctx.db),
            Arc::clone(&ctx.state.session),
            Arc::clone(ctx.realtime),
            ctx.data_dir.to_owned(),
            id,
            None,
            &RouteSessionInbox,
        );
        let batch_id = batch.to_string();
        let detail = tokio::spawn(async move { backend.inspect_batch(batch_id).await })
            .await
            .unwrap_or_else(|_| {
                Err(crate::orchestration::pm_mcp::PmToolError::new(
                    "db_error",
                    "Batch inspect task failed",
                ))
            });
        return Some(match detail {
            Ok(result) => json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp),
            Err(err) => ctx.err(
                match err.code.as_str() {
                    "plan_not_found" => StatusCode::NOT_FOUND,
                    "db_error" => StatusCode::INTERNAL_SERVER_ERROR,
                    _ => StatusCode::CONFLICT,
                },
                &err.code,
                &err.message,
            ),
        });
    }
    if *method == Method::POST
        && let ["", "projects", project, "swarm", "batches", batch, "retry"] =
            path.split('/').collect::<Vec<_>>().as_slice()
    {
        if let Some(resp) = authorize_swarm_batch_decision(
            ctx,
            project,
            "Only a human owner can retry a batch",
            true,
        )
        .await
        {
            return Some(resp);
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct BatchRetryRequest {
            plan_sha: String,
            slice_refs: Option<Vec<String>>,
        }
        let Ok(body) = serde_json::from_slice::<BatchRetryRequest>(ctx.body) else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected planSha and optional sliceRefs",
            ));
        };
        let mut id = project.to_string();
        match run_db(ctx.db, Registry::aliases).await {
            Ok(registry) => registry.storage_id(&mut id),
            Err(err) => return Some(db_error_response(err, &b1)),
        }
        let backend = crate::orchestration::pm_runtime::DeskPmBackend::new(
            Arc::clone(ctx.db),
            Arc::clone(&ctx.state.session),
            Arc::clone(ctx.realtime),
            ctx.data_dir.to_owned(),
            id,
            None,
            &RouteSessionInbox,
        );
        let batch_id = batch.to_string();
        let outcome = tokio::spawn(async move {
            backend
                .retry_batch_failed(batch_id, body.plan_sha, body.slice_refs)
                .await
        })
        .await
        .unwrap_or_else(|_| {
            Err(crate::orchestration::pm_mcp::PmToolError::new(
                "db_error",
                "Batch retry task failed",
            ))
        });
        return Some(match outcome {
            Ok(result) => json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp),
            Err(err) => {
                let status = match err.code.as_str() {
                    "plan_not_found" => StatusCode::NOT_FOUND,
                    "invalid_request"
                    | "invalid_slice_ref"
                    | "provider_not_selected"
                    | "unknown_provider"
                    | "unsupported_af_coding_provider" => StatusCode::BAD_REQUEST,
                    "estop_active" | "protected_path" => StatusCode::FORBIDDEN,
                    "af_board_unavailable"
                    | "boot_hold_active"
                    | "safe_read_only"
                    | "capability_unavailable"
                    | "scope_measurement_degraded"
                    | crate::orchestration::pm_workflow::CHECK_UNAVAILABLE => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                    "db_error" => StatusCode::INTERNAL_SERVER_ERROR,
                    _ => StatusCode::CONFLICT,
                };
                if let Some(missing) = err.missing.as_deref() {
                    json_response_opts(
                        status,
                        &json!({
                            "error": {
                                "code": err.code,
                                "message": err.message,
                                "missing": missing,
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                } else {
                    ctx.err(status, &err.code, &err.message)
                }
            }
        });
    }
    if *method == Method::POST
        && let [
            "",
            "projects",
            project,
            "swarm",
            "batches",
            batch,
            action @ ("approve" | "reject"),
        ] = path.split('/').collect::<Vec<_>>().as_slice()
    {
        let approve = *action == "approve";
        if let Some(resp) = authorize_swarm_batch_decision(
            ctx,
            project,
            "Only a human owner can decide a batch",
            approve,
        )
        .await
        {
            return Some(resp);
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct BatchDecision {
            plan_sha: String,
            #[serde(default)]
            compositions_shown: bool,
        }
        let Ok(body) = serde_json::from_slice::<BatchDecision>(ctx.body) else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Expected planSha",
            ));
        };
        let mut id = project.to_string();
        match run_db(ctx.db, Registry::aliases).await {
            Ok(registry) => registry.storage_id(&mut id),
            Err(err) => return Some(db_error_response(err, &b1)),
        }
        let backend = crate::orchestration::pm_runtime::DeskPmBackend::new(
            Arc::clone(ctx.db),
            Arc::clone(&ctx.state.session),
            Arc::clone(ctx.realtime),
            ctx.data_dir.to_owned(),
            id,
            None,
            &RouteSessionInbox,
        );
        let batch_id = batch.to_string();
        let decision = tokio::spawn(async move {
            backend
                .decide_batch(batch_id, body.plan_sha, approve, body.compositions_shown)
                .await
        })
        .await
        .unwrap_or_else(|_| {
            Err(crate::orchestration::pm_mcp::PmToolError::new(
                "db_error",
                "Batch decision task failed",
            ))
        });
        return Some(match decision {
            Ok(result) => json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp),
            Err(err) => {
                let status = match err.code.as_str() {
                    "plan_not_found" => StatusCode::NOT_FOUND,
                    "provider_not_selected"
                    | "unknown_provider"
                    | "unsupported_af_coding_provider" => StatusCode::BAD_REQUEST,
                    "estop_active" | "protected_path" => StatusCode::FORBIDDEN,
                    "af_board_unavailable"
                    | "boot_hold_active"
                    | "safe_read_only"
                    | "capability_unavailable"
                    | "scope_measurement_degraded"
                    | crate::orchestration::pm_workflow::CHECK_UNAVAILABLE => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                    "db_error" => StatusCode::INTERNAL_SERVER_ERROR,
                    _ => StatusCode::CONFLICT,
                };
                if let Some(missing) = err.missing.as_deref() {
                    json_response_opts(
                        status,
                        &json!({
                            "error": {
                                "code": err.code,
                                "message": err.message,
                                "missing": missing,
                            }
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                } else {
                    ctx.err(status, &err.code, &err.message)
                }
            }
        });
    }
    let resolution_id = path
        .strip_prefix("/conflicts/")
        .and_then(|tail| tail.strip_suffix("/resolve"))
        .filter(|id| !id.is_empty() && !id.contains('/'));
    if (path == "/sessions" || resolution_id.is_some()) && *method == Method::POST {
        let create_recall_scope = match crate::routes_batch3::recall_scope_for_request(ctx) {
            Ok(scope) => scope,
            Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
        };
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let decision_id = resolution_id.or_else(|| body["replacesConflict"].as_str());
        let _decision_guard = if let Some(id) = decision_id {
            if let Err(err) = conflicts::owner(ctx.actor) {
                return Some(db_error_response(err, &b1));
            }
            let hash = raw_message_sha256(id);
            Some(
                ctx.state
                    .session_lock(&format!("af:resolution:{}", &hash[..2]))
                    .lock_owned()
                    .await,
            )
        } else {
            None
        };
        let (mut body, force) = if let Some(id) = resolution_id {
            let id = id.to_owned();
            let actor = ctx.actor.to_owned();
            match run_db(ctx.db, move |db| conflicts::decide(db, &id, &actor, body)).await {
                Ok(conflicts::Decision::Respond(response)) => {
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &response,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Ok(conflicts::Decision::Retry(start, force)) => (start, Some(force)),
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else {
            (body, None)
        };
        if body.get("conflict").is_some_and(|v| !v.is_null()) {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "conflict_id_required",
                "Resolve the saved conflict by id.",
            ));
        }
        if let Err(att_err) = validate_chat_attachments(&body) {
            return Some(ctx.err(att_err.status, att_err.code, &att_err.message));
        }
        if let Some(provider) = body.get("provider").and_then(Value::as_str)
            && let Err(err) = team_command_text(provider, &body, "messages")
        {
            return Some(db_error_response(err, &b1));
        }
        let guard_ctx = ctx.as_material_guard();
        let target_project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let verified_material = match crate::project_materials::verify_material_ref_for_send(
            &guard_ctx,
            &body,
            MaterialSendTarget::SessionCreate { target_project_id },
        )
        .await
        {
            Ok(verified) => verified,
            Err(resp) => return Some(*resp),
        };
        let has_initial_attachments = body
            .get("input")
            .and_then(|v| v.get("attachments"))
            .or_else(|| body.get("attachments"))
            .and_then(Value::as_array)
            .is_some_and(|arr| !arr.is_empty());
        let has_initial_turn = extract_prompt_text(&body).is_some() || has_initial_attachments;
        if has_initial_turn
            && let Some(verified) = verified_material
            && let Err(err) = verified.apply(&mut body)
        {
            return Some(db_error_response(err, &b1));
        }
        if body
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(is_af_inbox_id)
        {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_session_id",
                "Session id cannot use reserved af: prefix.",
            ));
        }
        let data_dir = ctx.data_dir.to_path_buf();
        let mut body_create = body.clone();
        let host_mode_create = ctx.host_state.current_mode();
        let create_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
        let is_conflict_resolution = resolution_id.is_some();
        let top_blackbox_create = body.get("blackbox").and_then(Value::as_bool) == Some(true)
            || crate::policy_shadow::is_blackbox_start_meta(
                body.get("startMeta").or_else(|| body.get("start_meta")),
            );
        crate::policy_shadow::strip_client_policy_start_meta(&mut body_create);
        let is_mobile_standard_create = ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD
            || ctx.actor.starts_with("mobile:standard:");
        let create_actor_label = ctx.actor.to_string();
        let create_mobile_verified = if is_mobile_standard_create {
            ctx.bearer_token
                .and_then(|token| ctx.b2.verify_cds_token(token))
                .filter(|v| v.scope == crate::http_primitives::SCOPE_MOBILE_STANDARD)
        } else {
            None
        };
        let create_mobile_device_id = create_mobile_verified
            .as_ref()
            .map(|v| v.session_id.clone());
        let create_audit_actor_ok = create_actor_label.clone();
        let create_audit_device_ok = create_mobile_device_id.clone();
        let create_mobile_verified_for_db = create_mobile_verified.clone();
        let create_body_has_explicit_account = matches!(
            parse_explicit_account_id(&body_create),
            Ok(ExplicitAccountId::Value(_))
        );
        let provider_update_create = Arc::clone(&ctx.state.env.provider_update);
        let resolved_res = run_db(ctx.db, move |db| {
            if has_initial_turn
                && let Err(reason) =
                    crate::policy_shadow::enforce_stop_policy(db, host_mode_create, false, false)
            {
                return Err(crate::policy_shadow::stop_deny_db_error(reason));
            }
            let registry = if let Some(Value::String(id)) = body_create.get_mut("projectId") {
                let registry = Registry::aliases(db)?;
                registry.storage_id(id);
                registry
            } else {
                Registry::default()
            };
            let project_id = body_create
                .get("projectId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let default_role = if project_id.is_some() { "pm" } else { "worker" };
            let is_everyday = body_create
                .get("sessionMode")
                .or_else(|| body_create.get("session_mode"))
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|m| {
                    m.eq_ignore_ascii_case("general")
                        || m.eq_ignore_ascii_case("ideation")
                        || m.eq_ignore_ascii_case("doc")
                });
            if !is_everyday {
                match body_create.get("role") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(raw)) if raw.trim().is_empty() => {}
                    Some(Value::String(raw)) => {
                        af_desk_db::models::validate_session_role(raw)?;
                    }
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_session_role",
                            message: "Unsupported session role".to_string(),
                        });
                    }
                }
            }
            let role = body_create
                .get("role")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_role);
            let mut resolved = resolve_session_body_with_enabled_provider(
                db,
                &data_dir,
                role,
                project_id,
                None,
                &body_create,
            )?;
            let mut explicit_account_missing = false;
            let req_provider_raw = resolved
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("");
            let norm_prov =
                af_desk_db::normalize_provider_id(&req_provider_raw.trim().to_ascii_lowercase())
                    .to_string();
            let explicit_req_account = match parse_explicit_account_id(&body_create)? {
                ExplicitAccountId::Value(id) => Some(id),
                ExplicitAccountId::Omitted | ExplicitAccountId::NullOrEmpty => None,
            };
            if is_mobile_standard_create
                && let Some(ref requested_acc_id) = explicit_req_account
            {
                let allow_setting =
                    af_desk_db::read_mobile_allow_conversation_account_switch_from_dir(&data_dir);
                let project_allowed = mobile_project_allowed_fail_closed(
                    create_mobile_verified_for_db.as_ref(),
                    project_id,
                    &registry,
                );
                if !allow_setting || !project_allowed {
                    let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                        actor_kind: &create_actor_label,
                        device_id: create_mobile_device_id.as_deref(),
                        provider: &norm_prov,
                        account_id: Some(requested_acc_id.as_str()),
                        project_id,
                        session_id: None,
                        action: "session_create_account_select",
                        outcome: "denied",
                        reason_code: Some("mobile_account_switch_forbidden"),
                        auth_generation: None,
                    });
                    return Err(DbError::Forbidden {
                        code: "mobile_account_switch_forbidden",
                        message:
                            "Mobile conversation account switching is not permitted for this session"
                                .to_string(),
                    });
                }
                let matched_account = db.get_provider_account(requested_acc_id).ok();
                let valid_active = matched_account.as_ref().is_some_and(|acc| {
                    acc.get("enabled").and_then(Value::as_bool) == Some(true)
                        && acc.get("archivedAt").is_none_or(Value::is_null)
                        && acc
                            .get("providerKind")
                            .and_then(Value::as_str)
                            .is_some_and(|k| {
                                af_desk_db::normalize_provider_id(&k.trim().to_ascii_lowercase())
                                    == norm_prov
                            })
                });
                if !valid_active {
                    let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                        actor_kind: &create_actor_label,
                        device_id: create_mobile_device_id.as_deref(),
                        provider: &norm_prov,
                        account_id: Some(requested_acc_id.as_str()),
                        project_id,
                        session_id: None,
                        action: "session_create_account_select",
                        outcome: "denied",
                        reason_code: Some("account_unavailable"),
                        auth_generation: None,
                    });
                    return Err(DbError::Conflict {
                        code: "account_unavailable",
                        message: format!(
                            "Selected account '{requested_acc_id}' is unavailable for '{norm_prov}'"
                        ),
                    });
                }
            }
            let raw_project_default_account = project_id
                .and_then(|pid| db.get_project(pid).ok())
                .and_then(|proj| proj.default_accounts.get(&norm_prov).cloned());
            let valid_project_default_account =
                resolve_valid_project_default_account(db, project_id, &norm_prov);
            if explicit_req_account.is_none()
                && let Some(ref default_acc_id) = valid_project_default_account
                && let Some(obj) = resolved.as_object_mut()
            {
                obj.insert(
                    "accountId".to_string(),
                    Value::String(default_acc_id.clone()),
                );
            }
            let explicit_req_account_for_headroom = explicit_req_account.clone();
            if crate::capability::misc::is_multi_account_login_available(None, Some(&data_dir)) {
                let create_is_owner =
                    crate::http_primitives::is_owner_approval_actor(&create_actor_label)
                        && !is_mobile_standard_create;
                let owner_rotate_on_create = create_is_owner
                    && crate::account_failover::is_owner_rotation_enabled_for(
                        &data_dir, &norm_prov, true,
                    );
                let chosen_explicit_is_default = explicit_req_account.is_none();
                let chosen_explicit = explicit_req_account.or(raw_project_default_account);
                let mut all_accounts = db.list_provider_accounts().unwrap_or_default();
                let probes_for_create = crate::provider_secrets_store::read_probes_map(&data_dir);
                crate::account_failover::merge_probe_snapshots_into_accounts(
                    &mut all_accounts,
                    &probes_for_create,
                );
                let default_provider_mismatch = chosen_explicit_is_default
                    && chosen_explicit.as_deref().is_some_and(|specified| {
                        all_accounts.iter().any(|acc| {
                            acc.get("id").and_then(Value::as_str) == Some(specified)
                                && acc
                                    .get("providerKind")
                                    .and_then(Value::as_str)
                                    .is_none_or(|k| {
                                        af_desk_db::normalize_provider_id(
                                            &k.trim().to_ascii_lowercase(),
                                        ) != norm_prov
                                    })
                        })
                    });
                let active_provider_accounts: Vec<&Value> = all_accounts
                    .iter()
                    .filter(|acc| {
                        acc.get("enabled").and_then(Value::as_bool) == Some(true)
                            && acc.get("archivedAt").is_none_or(Value::is_null)
                            && acc.get("providerKind").and_then(Value::as_str).is_some_and(
                                |k| {
                                    af_desk_db::normalize_provider_id(
                                        &k.trim().to_ascii_lowercase(),
                                    ) == norm_prov
                                },
                            )
                    })
                    .collect();
                let (target_account_id, target_is_sub_cli) =
                    if let Some(ref specified) = chosen_explicit {
                        if let Some(found) = active_provider_accounts.iter().find(|a| {
                            a.get("id").and_then(Value::as_str) == Some(specified.as_str())
                                && (!owner_rotate_on_create
                                    || !chosen_explicit_is_default
                                    || !crate::account_selection::account_is_billing_inactive(a))
                        }) {
                            let is_sub = found.get("authMode").and_then(Value::as_str)
                                == Some("subscription_cli");
                            (
                                found
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .map(ToString::to_string),
                                is_sub,
                            )
                        } else if owner_rotate_on_create
                            && chosen_explicit_is_default
                            && !default_provider_mismatch
                            && let crate::account_failover::BackupSelectionOutcome::Selected(
                                fallback,
                            ) = crate::account_failover::select_next_backup_account(
                                &crate::account_failover::BackupSelectionRequest {
                                    provider: &norm_prov,
                                    provider_capabilities:
                                        crate::account_failover::provider_account_capabilities_for(
                                            &norm_prov,
                                        ),
                                    settings:
                                        &af_desk_db::settings::read_account_failover_settings_from_dir(
                                            &data_dir,
                                        ),
                                    accounts: &all_accounts,
                                    windows: &db.usage_limits().map(|r| r.windows).unwrap_or_default(),
                                    current_account_id: Some(specified.as_str()),
                                    attempted_account_ids: &[],
                                    now_ms: chrono::Utc::now().timestamp_millis(),
                                    class_b_disabled: false,
                                },
                            )
                        {
                            (Some(fallback.id), true)
                        } else {
                            explicit_account_missing = true;
                            (Some(specified.clone()), true)
                        }
                    } else if active_provider_accounts.len() >= 2 {
                        return Err(DbError::Conflict {
                            code: "account_selection_required",
                            message: format!(
                                "Multiple active accounts exist for '{norm_prov}'; specify accountId or set a project default account"
                            ),
                        });
                    } else {
                        let first = active_provider_accounts.first().copied();
                        let is_sub = first
                            .and_then(|a| a.get("authMode").and_then(Value::as_str))
                            == Some("subscription_cli");
                        (
                            first
                                .and_then(|a| a.get("id").and_then(Value::as_str))
                                .map(ToString::to_string),
                            is_sub,
                        )
                    };
                if let Some(ref resolved_acc_id) = target_account_id {
                    if explicit_account_missing && (!has_initial_turn || default_provider_mismatch) {
                        return Err(DbError::Conflict {
                            code: "account_unavailable",
                            message: format!(
                                "Selected account '{resolved_acc_id}' is unavailable for '{norm_prov}'"
                            ),
                        });
                    }
                    if let Some(obj) = resolved.as_object_mut() {
                        obj.insert(
                            "accountId".to_string(),
                            Value::String(resolved_acc_id.clone()),
                        );
                    }
                    if !explicit_account_missing && target_is_sub_cli {
                        let probes = crate::provider_secrets_store::read_probes_map(&data_dir);
                        let ver_state = probes
                            .get(resolved_acc_id)
                            .map(|p| p.effective_verification_state().to_string());
                        match ver_state.as_deref() {
                            Some("verified") => {}
                            Some("needs_login") => {
                                return Err(DbError::Conflict {
                                    code: "account_login_required",
                                    message: format!(
                                        "Account '{resolved_acc_id}' requires official CLI login"
                                    ),
                                });
                            }
                            Some("unsupported") => {
                                return Err(DbError::Conflict {
                                    code: "account_multi_login_unsupported",
                                    message: format!(
                                        "Multi-account isolation is unsupported for '{resolved_acc_id}'"
                                    ),
                                });
                            }
                            _ => {
                                return Err(DbError::Conflict {
                                    code: "account_identity_unverified",
                                    message: format!(
                                        "Account '{resolved_acc_id}' identity is unverified"
                                    ),
                                });
                            }
                        }
                    }
                }
            }
            let settings = af_desk_db::read_settings_json(&data_dir);
            let (mut autonomy_input, effective_grant) =
                crate::policy_shadow::build_session_body_autonomy_input(
                    db,
                    &settings,
                    &resolved,
                    role,
                    create_actor_grant,
                    None,
                );
            autonomy_input.is_blackbox |= top_blackbox_create;
            let enforced_autonomy = if has_initial_turn {
                let req_provider = resolved
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let req_model = resolved.get("model").and_then(Value::as_str);
                let req_account = resolved.get("accountId").and_then(Value::as_str);
                let write_targets = crate::policy_shadow::resolve_session_body_write_targets_on_db(
                    db,
                    &resolved,
                    &autonomy_input,
                );
                let req_policy_account =
                    crate::policy_shadow::precheck_account(db, req_provider, req_account);
                let policy_enforced = crate::policy_shadow::enforce_provider_policy(
                    crate::policy_shadow::ProviderPolicyParams {
                        db,
                        data_dir: &data_dir,
                        host_mode: host_mode_create,
                        scope_paused: false,
                        project_paused: false,
                        requested_provider: req_provider,
                        requested_model: req_model,
                        requested_account: req_policy_account,
                        account_ready: !explicit_account_missing,
                        backup_accounts: Vec::new(),
                        write_targets,
                        autonomy: autonomy_input,
                    },
                )
                .map_err(|reason| {
                    crate::policy_shadow::stop_deny_db_error_for_account(
                        db,
                        req_provider,
                        req_policy_account,
                        reason,
                    )
                })?;
                if provider_update_create
                    .is_provider_id_updating(&policy_enforced.resolved_model.provider)
                {
                    return Err(crate::provider_update::provider_update_in_progress_db_error());
                }
                if let Some(model) =
                    crate::policy_shadow::resolved_model_for_cli(&policy_enforced.resolved_model)
                    && let Some(obj) = resolved.as_object_mut()
                {
                    obj.insert("model".to_string(), Value::String(model));
                }
                policy_enforced.autonomy
            } else {
                af_protocol::policy::effective_autonomy(&autonomy_input).0
            };
            if let Some(obj) = resolved.as_object_mut() {
                apply_start_meta_policy_fields(obj, None, effective_grant, top_blackbox_create);
            }
            let req_provider_check = resolved
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("");
            let req_plan_mode = resolved
                .get("planMode")
                .or_else(|| resolved.get("plan_mode"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if crate::providers::is_agy_read_only_session_input(
                &data_dir,
                req_provider_check,
                role,
                Some(enforced_autonomy.as_str()),
                req_plan_mode,
            ) {
                return Err(agy_ro_conflict_err());
            }
            crate::session_runner::require_start_folder(db, role, &resolved)?;
            let initial_guard = if has_initial_turn {
                authorize_session_turn_with_host_mode(db, host_mode_create, role, project_id)?
            } else {
                None
            };
            let applied_headroom = if let Some(raw_headroom_sel) =
                crate::provider_headroom::extract_headroom_selection_value(&body_create)
            {
                let selection =
                    crate::provider_headroom::parse_headroom_selection(raw_headroom_sel)?;
                if !crate::provider_headroom::is_headroom_session_kind_supported(
                    &body_create,
                    is_conflict_resolution,
                    is_everyday,
                    role,
                    top_blackbox_create,
                ) {
                    return Err(DbError::InvalidInput {
                        code: "invalid_headroom_selection",
                        message: "headroomSelection is not supported for this session kind"
                            .to_string(),
                    });
                }
                let applied = crate::provider_headroom::AppliedHeadroomSelection {
                    project_id: project_id.map(ToString::to_string),
                    provider: req_provider_check.to_string(),
                    explicit_account_id: explicit_req_account_for_headroom,
                    selection,
                };
                applied.verify_on_db(db, &data_dir, chrono::Utc::now())?;
                if let Some(obj) = resolved.as_object_mut() {
                    let meta = obj
                        .entry("startMeta".to_string())
                        .or_insert_with(|| Value::Object(serde_json::Map::new()));
                    if let Some(meta_obj) = meta.as_object_mut() {
                        meta_obj.insert(
                            crate::provider_headroom::HEADROOM_SELECTION_CONFIRMED_KEY.to_string(),
                            Value::Bool(true),
                        );
                    }
                    obj.remove("headroomSelection");
                    obj.remove("headroom_selection");
                }
                Some(applied)
            } else {
                None
            };
            let create_provenance = crate::policy_shadow::TurnProvenance {
                grant: effective_grant,
                attended: autonomy_input.attended,
            };
            Ok((
                resolved,
                initial_guard,
                create_provenance,
                registry,
                applied_headroom,
            ))
        })
        .await;
        let (mut resolved, initial_guard, create_provenance, registry, applied_headroom) =
            match resolved_res {
                Ok(pair) => pair,
                Err(DbError::Conflict { code, .. })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    return Some(crate::providers::agy_read_only_unavailable_response(
                        Some(ctx.data_dir),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Err(err) => return Some(db_error_response(err, &b1)),
            };
        let normalized_effort = match ctx.validate_session_create_effort(&resolved) {
            Ok(af_desk_db::write_sessions::TurnEffortPatch::Set(norm)) => Some(norm),
            Ok(_) => None,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if let Some(norm) = normalized_effort
            && let Some(obj) = resolved.as_object_mut()
        {
            obj.insert("effort".to_string(), Value::String(norm.clone()));
            if let Some(input_obj) = obj.get_mut("input").and_then(Value::as_object_mut)
                && input_obj.contains_key("effort")
            {
                input_obj.insert("effort".to_string(), Value::String(norm));
            }
        }
        let raw_service_tier = resolved
            .get("serviceTier")
            .or_else(|| resolved.get("service_tier"))
            .cloned();
        if raw_service_tier.is_some() {
            let create_provider = resolved
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let create_model = resolved.get("model").and_then(Value::as_str);
            match crate::session_runner::validate_provider_service_tier_patch(
                ctx.model_discovery,
                create_provider,
                create_model,
                raw_service_tier.as_ref(),
            ) {
                Ok(Some(Some(norm))) => {
                    if let Some(obj) = resolved.as_object_mut() {
                        obj.insert("serviceTier".to_string(), Value::String(norm));
                        obj.remove("service_tier");
                    }
                }
                Ok(Some(None)) => {
                    if let Some(obj) = resolved.as_object_mut() {
                        obj.insert("serviceTier".to_string(), Value::Null);
                        obj.remove("service_tier");
                    }
                }
                Ok(None) => {}
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        }
        if let Some(obj) = resolved.as_object_mut() {
            obj.remove("appliedQuotes");
        }
        let initial_command = match team_command_text(
            resolved["provider"].as_str().unwrap_or_default(),
            &body,
            "messages",
        ) {
            Ok(command) => command,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let create_project_id = resolved
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let create_actor = ctx.actor.to_string();
        let create_data_dir = ctx.data_dir.to_path_buf();
        let create_direct_owner_launch = crate::approved_recall::body_is_direct_owner_launch(&body);
        let create_exclude_memory_ids = crate::approved_recall::exclude_memory_ids_from_body(&body);
        let create_quote_scope = create_recall_scope.clone();
        let original_start = if body["workKey"].is_string() || body["replacesConflict"].is_string()
        {
            body.clone()
        } else {
            Value::Null
        };
        let create_quote_check = run_db(ctx.db, move |db| {
            let mut body_for_quotes = body;
            match crate::conversation_recall::validate_and_prepare_session_create_quotes_on_db(
                db,
                &create_data_dir,
                &create_actor,
                &create_quote_scope,
                create_project_id.as_deref(),
                has_initial_turn,
                &mut body_for_quotes,
            ) {
                Ok(pending_audit) => Ok(Ok((body_for_quotes, pending_audit))),
                Err(recall_err) => Ok(Err(recall_err)),
            }
        })
        .await;
        let (body, create_pending_recall_audit) = match create_quote_check {
            Ok(Ok(pair)) => pair,
            Ok(Err(recall_err)) => {
                return Some(recall_err.into_response(ctx.csp_host, ctx.skip_csp));
            }
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let create_quoted_sources = crate::approved_recall::quoted_sources_from_body(&body);
        let create_initiator = af_desk_db::UsageInitiatorKind::for_session_start(
            resolved.get("startedBy").unwrap_or(&Value::Null),
            Some(create_actor_grant),
            false,
        );
        let _start_guard = if let (Some(project), Some(key)) =
            (resolved["projectId"].as_str(), resolved["workKey"].as_str())
        {
            let hash = raw_message_sha256(&json!([project.trim(), key.trim()]).to_string());
            Some(
                ctx.state
                    .session_lock(&format!("af:work-key:{}", &hash[..2]))
                    .lock_owned()
                    .await,
            )
        } else {
            None
        };
        let create_force = force.clone();
        if has_initial_turn
            && let Err(err) = af_desk_db::write_sessions::reject_reserved_client_message_id(&body)
        {
            return Some(db_error_response(err, &b1));
        }
        let owner = conflicts::owner(ctx.actor)
            .ok()
            .map(|()| ctx.actor.to_owned());
        let headroom_data_dir = ctx.data_dir.to_path_buf();
        let checks_enabled = crate::completion_checks::is_feature_enabled(&ctx.state.session);
        let precheck_body = (has_initial_turn
            && body
                .get("input")
                .and_then(|v| v.get("attachments"))
                .or_else(|| body.get("attachments"))
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty()))
        .then(|| body.clone());
        let created_res = run_db(ctx.db, move |db| {
            if let Some(ref raw_body) = precheck_body {
                prevalidate_body_attachments_on_db(raw_body, &headroom_data_dir, db)
                    .map_err(attachment_error_to_db_error)?;
            }
            if let Some(applied) = &applied_headroom {
                applied.verify_on_db(db, &headroom_data_dir, chrono::Utc::now())?;
            }
            let start = db.create_checked_session(
                &resolved,
                create_initiator,
                &original_start,
                owner.as_deref(),
                create_force.as_ref(),
                has_initial_turn,
            )?;
            let CheckedStart::Created(session, seq) = start else {
                return Ok(start);
            };
            if is_mobile_standard_create
                && create_body_has_explicit_account
                && let Some(selected_account) = session.account_id.as_deref()
            {
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &create_audit_actor_ok,
                    device_id: create_audit_device_ok.as_deref(),
                    provider: &session.provider,
                    account_id: Some(selected_account),
                    project_id: session.project_id.as_deref(),
                    session_id: Some(&session.id),
                    action: "session_create_account_select",
                    outcome: "allowed",
                    reason_code: None,
                    auth_generation: None,
                });
            }
            let mut shown = crate::completion_checks::show_approved_commands_on_db(
                db,
                checks_enabled,
                &headroom_data_dir,
                *session,
            );
            crate::policy_shadow::populate_session_effective_autonomy_on_db(
                db,
                &headroom_data_dir,
                &mut shown,
            );
            Ok(CheckedStart::Created(Box::new(shown), seq))
        })
        .await;
        let (mut session, mut seq) = match created_res {
            Ok(CheckedStart::Created(session, seq)) => (*session, seq),
            Ok(CheckedStart::Conflict(mut conflict)) => {
                conflicts::public_record(&registry, &mut conflict);
                return Some(json_response_opts(
                    StatusCode::CONFLICT,
                    &conflict,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let mut created_applied_quotes: Option<Value> = None;
        let mut created_planned_memory_ids: Vec<String> = Vec::new();
        let mut created_command = None;
        let turn_force = force.clone();
        let turn_owner = conflicts::owner(ctx.actor)
            .ok()
            .map(|()| ctx.actor.to_owned());

        if let Some(text) = initial_command
            && let Some(project_id) = team_project(&session, ctx.data_dir)
        {
            let command = PmTeamCommand {
                project_id: project_id.clone(),
                provider: session.provider.clone(),
                model: session
                    .model
                    .clone()
                    .filter(|m| !m.trim().is_empty())
                    .unwrap_or_else(|| "default".to_owned()),
                account: session.account_id.clone(),
                effort: session.effort.clone(),
                text,
            };
            let lock = ctx.state.session_lock(&session.id);
            let _guard = lock.lock().await;
            let key = session.id.clone();
            let approve = crate::http_primitives::is_owner_approval_actor(ctx.actor)
                || ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD;
            let data_dir = ctx.data_dir.to_path_buf();
            let recorded = run_db(ctx.db, move |db| {
                let source = TeamCommandSource::Initial(InitialTurnConflict {
                    force: turn_force.as_ref(),
                    owner: turn_owner.as_deref(),
                });
                let result =
                    command.record(db, &key, &body, approve, initial_guard.as_ref(), source)?;
                let mut refreshed = crate::completion_checks::show_approved_commands_on_db(
                    db,
                    checks_enabled,
                    &data_dir,
                    db.get_session(&key)?,
                );
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut refreshed,
                );
                Ok((refreshed, result))
            })
            .await;
            let (refreshed, result) = match recorded {
                Ok(pair) => pair,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            session = refreshed;
            seq = result["seq"].as_i64().unwrap_or(seq);
            created_command = Some(result);
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            if let Some(host) = ctx.state.session.work_tasks_host.get() {
                host.nudge();
            }
        } else if has_initial_turn {
            let data_dir_for_att = ctx.data_dir.to_path_buf();
            let sid_att = session.id.clone();
            let raw_body = body;
            let (mut sanitized_body, mut pending_uploads) =
                match tokio::task::spawn_blocking(move || {
                    stage_session_uploads(&data_dir_for_att, &sid_att, &raw_body)
                })
                .await
                {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(att_err)) => {
                        return Some(ctx.err(att_err.status, att_err.code, &att_err.message));
                    }
                    Err(err) => {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "internal_error",
                            &err.to_string(),
                        ));
                    }
                };
            let prompt = extract_prompt_text(&sanitized_body).unwrap_or_default();
            let lock = ctx.state.session_lock(&session.id);
            let _guard = lock.lock().await;
            let sid_c = session.id.clone();
            let project_id_for_art = session.project_id.clone();
            let data_dir_for_db = ctx.data_dir.to_path_buf();
            let recall_actor = ctx.actor.to_string();
            let turn_res = run_db(ctx.db, move |db| {
                let last_key = crate::policy_shadow::last_turn_provenance_key(&sid_c);
                let last_val = create_provenance.encode();
                let last_prov = af_desk_db::write_sessions::LastTurnProvenanceWrite {
                    key: &last_key,
                    value: &last_val,
                };
                let resolved_attachments = resolve_and_assign_body_attachments_on_db(
                    &mut sanitized_body,
                    &data_dir_for_db,
                    db,
                    pending_uploads.files_mut(),
                )
                .map_err(attachment_error_to_db_error)?;
                let prepared_artifacts =
                    pending_uploads.prepare_artifact_registrations(&data_dir_for_db);
                let now_ms = chrono::Utc::now().timestamp_millis();
                let mut register_on_tx =
                    |tx: &af_desk_db::rusqlite::Connection, resp: &Value| -> Result<(), DbError> {
                        if prepared_artifacts.is_empty() {
                            return Ok(());
                        }
                        let thread_id = resp
                            .get("threadId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty());
                        let item_id = resp
                            .get("itemId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty());
                        register_saved_attachments_as_artifacts_on_tx(
                            tx,
                            project_id_for_art.as_deref(),
                            Some(&sid_c),
                            thread_id,
                            item_id,
                            &prepared_artifacts,
                            now_ms,
                        )
                    };
                let turn_val = db.append_initial_session_turn_publishing_with_provenance_on_tx(
                    &sid_c,
                    &sanitized_body,
                    initial_guard.as_ref(),
                    (turn_force.as_ref(), turn_owner.as_deref()),
                    af_desk_db::write_sessions::SessionTurnHooks {
                        on_tx: Some(&mut register_on_tx),
                        publish: Some(&mut || pending_uploads.publish()),
                    },
                    &last_prov,
                )?;
                let saved_attachments = pending_uploads.finish();
                let is_dup = turn_val.get("duplicate").and_then(Value::as_bool) == Some(true);
                let mut planned_memory_ids = Vec::new();
                if !is_dup {
                    if let Some(ref audit) = create_pending_recall_audit {
                        audit.record_allow(db, &sid_c);
                    }
                    planned_memory_ids = crate::approved_recall::plan_new_session_recall_on_db(
                        db,
                        &data_dir_for_db,
                        &crate::approved_recall::NewSessionRecallRequest {
                            actor: &recall_actor,
                            session_id: &sid_c,
                            turn_id: turn_val
                                .get("turnId")
                                .and_then(Value::as_str)
                                .unwrap_or_default(),
                            direct_owner_launch: create_direct_owner_launch,
                            exclude_memory_ids: &create_exclude_memory_ids,
                            quoted_sources: &create_quoted_sources,
                            scope: &create_recall_scope,
                        },
                    );
                }
                let attachments = if !resolved_attachments.is_empty() {
                    resolved_attachments
                } else if saved_attachments.is_empty() {
                    rehydrate_saved_attachments_from_body_checked(
                        &sanitized_body,
                        &data_dir_for_db,
                        Some(db),
                    )
                    .map_err(|err| DbError::Conflict {
                        code: err.code,
                        message: err.message,
                    })?
                } else {
                    saved_attachments
                };
                let mut refreshed = db.get_session(&sid_c)?;
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir_for_db,
                    &mut refreshed,
                );
                Ok((refreshed, turn_val, attachments, planned_memory_ids))
            })
            .await;
            match turn_res {
                Ok((refreshed, turn_val, attachments, planned_memory_ids)) => {
                    created_planned_memory_ids = planned_memory_ids;
                    session = refreshed;
                    seq = turn_val.get("seq").and_then(Value::as_i64).unwrap_or(seq);
                    created_applied_quotes = turn_val.get("appliedQuotes").cloned();
                    let thread_id = turn_val
                        .get("threadId")
                        .and_then(Value::as_str)
                        .unwrap_or(&session.id)
                        .to_string();
                    let turn_id = turn_val
                        .get("turnId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    if turn_val.get("duplicate").and_then(Value::as_bool) != Some(true) {
                        crate::session_runner::spawn_session_turn_with_provenance(
                            SpawnTurnParams {
                                db: Arc::clone(ctx.db),
                                state: Arc::clone(&ctx.state.session),
                                realtime: Arc::clone(ctx.realtime),
                                data_dir: ctx.data_dir.to_path_buf(),
                                session: session.clone(),
                                thread_id,
                                turn_id,
                                prompt,
                                attachments,
                                is_queued_recovery: false,
                                turn_wake: None,
                            },
                            create_provenance,
                        );
                    }
                }
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        if let Some(force) = force {
            let result = run_db(ctx.db, move |db| {
                conflicts::reply(db, db.session_conflict(&force.id, &force.actor)?)
            })
            .await;
            return Some(match result {
                Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        registry.session(&mut session);
        let session_value = serialize_session_with_host_login_async(ctx, &session).await;
        let mut resp_payload = json!({
            "status": "started",
            "sessionId": session.id,
            "session": session_value,
            "seq": seq
        });
        if let Some(result) = created_command {
            for key in [
                "taskId",
                "planId",
                "turnId",
                "threadId",
                "itemId",
                "teamCommand",
                "pmModelCalls",
                "approved",
            ] {
                resp_payload[key] = result[key].clone();
            }
        }
        if let Some(applied) = created_applied_quotes {
            resp_payload["appliedQuotes"] = applied;
        }
        if !created_planned_memory_ids.is_empty() {
            resp_payload["plannedMemoryIds"] = json!(created_planned_memory_ids);
        }
        return Some(json_response_opts(
            StatusCode::CREATED,
            &resp_payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(rest) = path.strip_prefix("/sessions/") {
        let mut parts = rest.splitn(2, '/');
        let sid = parts.next()?.to_string();
        if sid.is_empty() {
            return None;
        }
        let sub = parts.next();

        if sub.is_none() && *method == Method::DELETE {
            return Some(super::session_delete::handle_delete_session(ctx, sid).await);
        }

        if sub == Some("chat-models") && *method == Method::GET {
            let accounts = run_db(ctx.db, move |db| {
                db.get_session(&sid)?.validate_wire_role()?;
                db.list_provider_accounts()
            })
            .await;
            return Some(match accounts {
                Ok(accounts) => ctx.chat_models(&accounts).await,
                Err(err) => db_error_response(err, &b1),
            });
        }

        if sub.is_none() && *method == Method::PATCH {
            let mut body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            match body.get("role") {
                None | Some(Value::Null) => {}
                Some(Value::String(raw)) if !raw.trim().is_empty() => {
                    if let Err(err) = af_desk_db::models::validate_session_role(raw) {
                        return Some(db_error_response(err, &b1));
                    }
                }
                Some(_) => {
                    return Some(db_error_response(
                        DbError::InvalidInput {
                            code: "invalid_session_role",
                            message: "Unsupported session role".to_string(),
                        },
                        &b1,
                    ));
                }
            }
            let deferred_switch_audit = match account_change_in_patch(ctx, &sid, &body).await {
                Ok(PatchAccountOutcome::SwitchSession) => {
                    return Some(handle_session_switch_account(ctx, sid, Some(body)).await);
                }
                Ok(PatchAccountOutcome::Continue(audit)) => audit,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let touches_effort_or_target = body.get("effort").is_some()
                || body.get("serviceTier").is_some()
                || body.get("service_tier").is_some()
                || body.get("provider").is_some()
                || body.get("model").is_some();
            if touches_effort_or_target {
                let requested_provider = match body.get("provider") {
                    None => None,
                    Some(Value::String(raw_p)) => match normalize_session_provider_id(raw_p) {
                        Some(norm) => Some(norm),
                        None => {
                            return Some(db_error_response(
                                DbError::InvalidInput {
                                    code: "unknown_provider",
                                    message: format!("Unknown provider: {}", raw_p.trim()),
                                },
                                &b1,
                            ));
                        }
                    },
                    Some(_) => {
                        return Some(db_error_response(
                            DbError::InvalidInput {
                                code: "unknown_provider",
                                message: "Field 'provider' must be a known provider ID string"
                                    .to_string(),
                            },
                            &b1,
                        ));
                    }
                };
                let sid_pre = sid.clone();
                let current = match run_db(ctx.db, move |db| {
                    let current = db.get_session(&sid_pre)?;
                    current.validate_wire_role()?;
                    Ok(current)
                })
                .await
                {
                    Ok(s) => s,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let eff_provider = match requested_provider {
                    Some(raw_p) => match patched_session_provider_id(&raw_p, &current.provider) {
                        Ok(norm) => norm,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    },
                    None => normalize_session_provider_id(&current.provider)
                        .unwrap_or_else(|| current.provider.clone()),
                };
                let eff_model = match body.get("model") {
                    Some(Value::Null) => None,
                    Some(Value::String(raw_m)) => {
                        let trimmed = raw_m.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    _ => current.model.clone(),
                };
                if let Some(raw_effort) = body.get("effort") {
                    if !raw_effort.is_null() {
                        match ctx.validate_default_turn_effort(
                            &body,
                            &eff_provider,
                            eff_model.as_deref(),
                        ) {
                            Ok(af_desk_db::write_sessions::TurnEffortPatch::Set(norm)) => {
                                if let Some(obj) = body.as_object_mut() {
                                    obj.insert("effort".to_string(), Value::String(norm));
                                }
                            }
                            Ok(_) => {}
                            Err(err) => return Some(db_error_response(err, &b1)),
                        }
                    }
                } else if let Some(existing_effort) = current.effort.as_deref() {
                    let probe = json!({ "effort": existing_effort });
                    if ctx
                        .validate_default_turn_effort(&probe, &eff_provider, eff_model.as_deref())
                        .is_err()
                        && let Some(obj) = body.as_object_mut()
                    {
                        obj.insert("effort".to_string(), Value::Null);
                    }
                }
                let raw_service_tier = body
                    .get("serviceTier")
                    .or_else(|| body.get("service_tier"))
                    .cloned();
                if raw_service_tier.is_some() {
                    match crate::session_runner::validate_provider_service_tier_patch(
                        ctx.model_discovery,
                        &eff_provider,
                        eff_model.as_deref(),
                        raw_service_tier.as_ref(),
                    ) {
                        Ok(Some(Some(norm))) => {
                            if let Some(obj) = body.as_object_mut() {
                                obj.insert("serviceTier".to_string(), Value::String(norm));
                                obj.remove("service_tier");
                            }
                        }
                        Ok(Some(None)) => {
                            if let Some(obj) = body.as_object_mut() {
                                obj.insert("serviceTier".to_string(), Value::Null);
                                obj.remove("service_tier");
                            }
                        }
                        Ok(None) => {}
                        Err(err) => return Some(db_error_response(err, &b1)),
                    }
                } else if let Some(existing_tier) = current.service_tier.as_deref() {
                    let current_provider_norm = normalize_session_provider_id(&current.provider)
                        .unwrap_or_else(|| current.provider.clone());
                    if eff_provider != current_provider_norm || eff_model != current.model {
                        let probe = Value::String(existing_tier.to_string());
                        if crate::session_runner::validate_provider_service_tier_patch(
                            ctx.model_discovery,
                            &eff_provider,
                            eff_model.as_deref(),
                            Some(&probe),
                        )
                        .is_err()
                            && let Some(obj) = body.as_object_mut()
                        {
                            obj.insert("serviceTier".to_string(), Value::Null);
                            obj.remove("service_tier");
                        }
                    }
                }
            }
            let touches_target = ["model", "provider", "accountId", "account_id"]
                .iter()
                .any(|key| body.get(*key).is_some());
            let disabled = read_disabled_providers(ctx.data_dir);
            let data_dir_patch = ctx.data_dir.to_path_buf();
            let patch_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
            let checks_enabled = crate::completion_checks::is_feature_enabled(&ctx.state.session);
            let res = run_db(ctx.db, move |db| {
                let current = db.get_session(&sid)?;
                current.validate_wire_role()?;
                let mut patch_body = body;
                af_desk_db::settings::canonicalize_requested_autonomy(&mut patch_body);
                if crate::policy_shadow::raises_read_only_chat(
                    &current,
                    patch_body.get("autonomy").and_then(Value::as_str),
                ) {
                    return Err(DbError::Conflict {
                        code: "session_read_only",
                        message:
                            "Review and side chats are read-only. To edit files, fork the chat and raise the permission there."
                                .to_string(),
                    });
                }
                let enable_blackbox = patch_body.get("blackbox").and_then(Value::as_bool)
                    == Some(true)
                    || crate::policy_shadow::is_blackbox_start_meta(
                        patch_body
                            .get("startMeta")
                            .or_else(|| patch_body.get("start_meta")),
                    );
                crate::policy_shadow::strip_client_policy_start_meta(&mut patch_body);
                if let Some(Value::String(raw_provider)) = patch_body.get("provider")
                    && let Some(norm) = normalize_session_provider_id(raw_provider)
                {
                    let current_norm = normalize_session_provider_id(&current.provider)
                        .unwrap_or_else(|| current.provider.clone());
                    if norm != current_norm && is_provider_disabled(&norm, &disabled) {
                        return Err(DbError::Conflict {
                            code: "provider_disabled",
                            message: format!(
                                "Provider '{norm}' is disabled in Settings -> Providers"
                            ),
                        });
                    }
                }
                let next_provider = patch_body
                    .get("provider")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&current.provider)
                    .to_string();
                let next_role = patch_body
                    .get("role")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&current.role)
                    .to_string();
                let next_plan_mode = patch_body
                    .get("planMode")
                    .or_else(|| patch_body.get("plan_mode"))
                    .and_then(Value::as_bool)
                    .unwrap_or(current.plan_mode);
                let settings = af_desk_db::read_settings_json(&data_dir_patch);
                let mut policy_meta =
                    enable_blackbox.then_some(af_desk_db::write_sessions::SessionPolicyMetaPatch {
                        elevation_grant: None,
                        blackbox: Some(true),
                    });
                let next_autonomy = if let Some(Value::String(requested_raw)) =
                    patch_body.get("autonomy").cloned()
                {
                    let mut candidate = current.clone();
                    candidate.provider = next_provider.clone();
                    candidate.role = next_role.clone();
                    candidate.plan_mode = next_plan_mode;
                    let req_model = patch_body
                        .get("model")
                        .and_then(Value::as_str)
                        .or(current.model.as_deref());
                    let (input, updated_grant) =
                        crate::policy_shadow::build_session_patch_autonomy_input(
                            db,
                            &settings,
                            &candidate,
                            &requested_raw,
                            req_model,
                            patch_actor_grant,
                        );
                    let (clamped, _) = af_protocol::policy::effective_autonomy(&input);
                    let clamped_str = clamped.as_str().to_string();
                    let grant_str =
                        crate::policy_shadow::elevation_grant_as_str(updated_grant).to_string();
                    match policy_meta.as_mut() {
                        Some(meta) => meta.elevation_grant = Some(grant_str),
                        None => {
                            policy_meta =
                                Some(af_desk_db::write_sessions::SessionPolicyMetaPatch {
                                    elevation_grant: Some(grant_str),
                                    blackbox: None,
                                });
                        }
                    }
                    clamped_str
                } else {
                    crate::session_runner::effective_session_autonomy_on_db(
                        db,
                        &data_dir_patch,
                        &current,
                    )
                };
                if crate::providers::is_agy_read_only_session_input(
                    &data_dir_patch,
                    &next_provider,
                    &next_role,
                    Some(&next_autonomy),
                    next_plan_mode,
                ) {
                    return Err(agy_ro_conflict_err());
                }
                let registry = session_registry(db, &current)?;
                if touches_target {
                    crate::policy_shadow::seed_provider_policy_logged(
                        db,
                        &data_dir_patch,
                        "session_patch",
                    );
                }
                let target_settings =
                    touches_target.then(|| af_desk_db::read_settings_json(&data_dir_patch));
                let unknown_origin_override = touches_target
                    .then(|| {
                        crate::policy_shadow::install_origin_unknown_override(
                            db,
                            &data_dir_patch,
                            af_policy::PolicyDenyReason::ModelNotAllowed,
                        )
                    })
                    .flatten();
                let stored_default_logins: Vec<String> = crate::providers::SupportedProvider::ALL
                    .iter()
                    .map(|provider| format!("default:{}", provider.id()))
                    .filter(|id| crate::policy_shadow::account_row_exists(db, id))
                    .collect();
                let (mut session, _) = db.update_session_with_target_check(
                    &sid,
                    &patch_body,
                    policy_meta.as_ref(),
                    |target| match &target_settings {
                        Some(settings)
                            if crate::policy_shadow::session_target_model_not_allowed(
                                settings,
                                target.provider,
                                target.model,
                                crate::policy_shadow::precheck_account_with(
                                    |id| stored_default_logins.iter().any(|stored| stored == id),
                                    target.provider,
                                    target.account_id,
                                ),
                            ) =>
                        {
                            match unknown_origin_override {
                                Some((code, message)) => Err(DbError::Conflict {
                                    code,
                                    message: message.to_string(),
                                }),
                                None => Err(crate::policy_shadow::stop_deny_db_error(
                                    af_policy::PolicyDenyReason::ModelNotAllowed,
                                )),
                            }
                        }
                        _ => Ok(()),
                    },
                )?;
                if let Some(audit) = deferred_switch_audit {
                    let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                        actor_kind: &audit.actor_kind,
                        device_id: audit.device_id.as_deref(),
                        provider: &audit.provider,
                        account_id: Some(&audit.account_id),
                        project_id: audit.project_id.as_deref(),
                        session_id: Some(&audit.session_id),
                        action: "session_switch_account",
                        outcome: "allowed",
                        reason_code: None,
                        auth_generation: None,
                    });
                }
                session = crate::completion_checks::show_approved_commands_on_db(
                    db,
                    checks_enabled,
                    &data_dir_patch,
                    session,
                );
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir_patch,
                    &mut session,
                );
                registry.session(&mut session);
                serialize_session_with_host_login(db, &session)
            })
            .await;
            if res.is_ok() {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok(session) => {
                    json_response_opts(StatusCode::OK, &session, ctx.csp_host, ctx.skip_csp)
                }
                Err(DbError::Conflict { code, .. })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    crate::providers::agy_read_only_unavailable_response(
                        Some(ctx.data_dir),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }

        if let Some(action) = sub {
            if let Some(resp) = crate::work_items::handle_session_work_items_route(
                method,
                sid.clone(),
                action,
                &ctx.route_request(),
            )
            .await
            {
                return Some(resp);
            }
            if let Some(resp) = crate::session_todos::handle_session_todos_route(
                method,
                sid.clone(),
                action,
                &ctx.route_request(),
            )
            .await
            {
                return Some(resp);
            }
            if let Some(resp) =
                super::session_flow::handle_session_flow_route(method, sid.clone(), action, ctx)
                    .await
            {
                return Some(resp);
            }
            if let Some(resp) = super::limit_resume_routes::handle_session_limit_resume_route(
                method,
                sid.clone(),
                action,
                ctx,
            )
            .await
            {
                return Some(resp);
            }
            if let Some(resp) = super::session_schedule_routes::handle_session_schedule_route(
                method, &sid, action, ctx,
            )
            .await
            {
                return Some(resp);
            }
            let vault_for_sr = ctx.state.vault();
            if let Some(resp) = crate::secret_requests::handle_session_secret_requests_route(
                method,
                sid.clone(),
                action,
                &ctx.route_request(),
                crate::secret_requests::SecretRequestsRouteDeps {
                    broker: &ctx.state.session.secret_requests,
                    vault: vault_for_sr.as_ref(),
                    env: &ctx.state.env,
                    recall_scope: crate::mobile_project_guard::read_scope(&b1.recall_scope),
                },
            )
            .await
            {
                return Some(resp);
            }
            if action == "switch-account" && *method == Method::POST {
                return Some(handle_session_switch_account(ctx, sid, None).await);
            }
            if action == "resume-recovery" && *method == Method::POST {
                let lock = ctx.state.session_lock(&sid);
                let _guard = lock.lock().await;
                crate::session_cli_process::refresh_unverified_for_session(ctx.db, &sid).await;
                crate::cut_turn_usage::recover_cut_turns(ctx.db, Some(&sid)).await;
                let res = resume_recovery::resume_session(
                    resume_recovery::ResumeHost {
                        db: ctx.db,
                        state: &ctx.state.session,
                        data_dir: ctx.data_dir,
                        host_mode: ctx.host_state.current_mode(),
                    },
                    &sid,
                    resume_recovery::ResumeStarter::Person(
                        crate::policy_shadow::TurnProvenance::for_actor(ctx.actor),
                    ),
                )
                .await;
                return Some(match res {
                    Ok((val, turn)) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        if let Some(turn) = turn {
                            turn.spawn(ctx.db, &ctx.state.session, ctx.realtime, ctx.data_dir);
                        } else {
                            crate::session_runner::drain_next_queued_turn(
                                ctx.db,
                                &ctx.state.session,
                                ctx.realtime,
                                ctx.data_dir,
                                &sid,
                            )
                            .await;
                        }
                        json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(DbError::Conflict { code, .. })
                        if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                    {
                        crate::providers::agy_read_only_unavailable_response(
                            Some(ctx.data_dir),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        db_error_response(err, &b1)
                    }
                });
            }
            if let Some(qrest) = action.strip_prefix("queue") {
                return handle_queue(method, sid, qrest, ctx).await;
            }
            if matches!(
                action,
                "messages" | "steer" | "interrupt" | "compact" | "respond" | "stop"
            ) && *method == Method::POST
            {
                let recall_scope = match crate::routes_batch3::recall_scope_for_request(ctx) {
                    Ok(scope) => scope,
                    Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
                };
                let mut body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                if let Err(err) =
                    af_desk_db::write_sessions::reject_reserved_client_message_id(&body)
                {
                    return Some(db_error_response(err, &b1));
                }
                if action == "interrupt" && body.get("checkOnly") == Some(&Value::Bool(true)) {
                    return Some(handle_stop_check(ctx, &sid, &b1).await);
                }
                if matches!(action, "messages" | "steer")
                    && let Some(text) = message_text(&body)
                    && crate::providers::SupportedProvider::ALL
                        .iter()
                        .any(|p| p.descriptor().team.is_command(text))
                {
                    let key = sid.clone();
                    let session = match run_db(ctx.db, move |db| db.get_session(&key)).await {
                        Ok(session) => session,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                    let selection = match ctx.chat_model_selection(&body).await {
                        Ok(selection) => selection,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                    let provider = selection
                        .as_ref()
                        .map_or(session.provider.as_str(), |sel| &sel.provider);
                    if let Err(err) = team_command_text(provider, &body, action) {
                        return Some(db_error_response(err, &b1));
                    }
                }
                if matches!(action, "messages" | "steer") {
                    if let Err(resp) = accept_session_material(ctx, &mut body, &sid).await {
                        return Some(*resp);
                    }
                } else if let Some(fields) = body.as_object_mut() {
                    fields.remove(MATERIAL_REF_KEY);
                }
                return Some(
                    match dispatch_session_turn_action(
                        ctx,
                        recall_scope,
                        sid,
                        action.to_string(),
                        body,
                        TurnOrigin::Owner,
                    )
                    .await
                    {
                        Ok(val) => {
                            json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => session_turn_error_response(ctx, err, &b1),
                    },
                );
            }
            if matches!(action, "fork" | "fork-preview" | "fork-confirm") && *method == Method::POST
            {
                return Some(match action {
                    "fork-preview" => handle_session_fork_preview(ctx, sid).await,
                    "fork-confirm" => handle_session_fork_confirm(ctx, sid).await,
                    _ => handle_session_fork(ctx, sid).await,
                });
            }
            if action == "side-chat" && *method == Method::POST {
                return Some(handle_session_side_chat(ctx, sid).await);
            }
            if action == "worktree-removal" {
                return match *method {
                    Method::GET => Some(handle_get_session_worktree_removal(ctx, sid).await),
                    Method::POST => Some(handle_post_session_worktree_removal(ctx, sid).await),
                    _ => None,
                };
            }
            if let Some(rest) = action
                .strip_prefix("work-tasks")
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            {
                return super::work_tasks::handle_work_tasks(method, &sid, rest, ctx).await;
            }
            if action == "agents" && *method == Method::GET {
                return Some(super::session_agents::list(&sid, ctx).await);
            }
            if let Some(rest) = action
                .strip_prefix("human-checks")
                .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            {
                return crate::human_checks::routes::handle_human_checks_route(
                    method, &sid, rest, ctx,
                )
                .await;
            }
            if (action == "archive" || action == "unarchive") && *method == Method::POST {
                let archive = action == "archive";
                if archive {
                    let sid_held = sid.clone();
                    if let Err(err) = run_db(ctx.db, move |db| {
                        db.ensure_session_archivable_no_held(&sid_held)
                    })
                    .await
                    {
                        return Some(db_error_response(err, &b1));
                    }
                }
                let stopped = if archive {
                    super::work_tasks::stop_before_archive(&sid, ctx).await
                } else {
                    BeforeLeaving::GoOn
                };
                if let BeforeLeaving::Refused(reply) = stopped {
                    return Some(reply);
                }
                let session_lease = ctx.state.session_lock(&sid).lock_owned().await;
                if let BeforeLeaving::Stopped(stopped) = &stopped
                    && let Some(reply) = super::work_tasks::refuse_if_open(ctx, stopped).await
                {
                    return Some(reply);
                }
                let sid_role_check = sid.clone();
                let registry = match run_db(ctx.db, move |db| {
                    let session = db.get_session(&sid_role_check)?;
                    session.validate_wire_role()?;
                    if archive {
                        db.ensure_session_archivable_no_held(&sid_role_check)?;
                    }
                    session_registry(db, &session)
                })
                .await
                {
                    Ok(registry) => registry,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let terminal_was_open =
                    archive && ctx.realtime.pty_sessions.has_live_terminal(&sid);
                let data_dir_archive = ctx.data_dir.to_path_buf();
                let checks_enabled =
                    crate::completion_checks::is_feature_enabled(&ctx.state.session);
                let db_task = Arc::clone(ctx.db);
                let state_task = Arc::clone(ctx.state);
                let realtime_task = Arc::clone(ctx.realtime);
                let sid_task = sid.clone();
                let archive_task = tokio::spawn(async move {
                    let sid_c = sid_task.clone();
                    let archive_commit = run_db(&db_task, move |db| {
                        let had_open_turn = archive && db.has_active_session_turn(&sid_c)?;
                        let non_held_ids = if archive {
                            db.list_non_held_queued_turn_ids(&sid_c)?
                        } else {
                            Vec::new()
                        };
                        let (session, seq) = db.set_session_archived(&sid_c, archive)?;
                        drop(stopped);
                        Ok((session, seq, had_open_turn, non_held_ids))
                    })
                    .await;
                    let (mut session, seq, had_open_turn, non_held_ids) = match archive_commit {
                        Ok(tuple) => tuple,
                        Err(err) => {
                            sync_db_events_and_notify(&db_task, &realtime_task).await;
                            return Err(err);
                        }
                    };
                    if archive {
                        cancel_active_turn(&state_task.session, &sid_task);
                        realtime_task.pty_sessions.kill_for_session(&sid_task).await;
                        crate::session_runner::clear_idle_team_turn_dirs(
                            &db_task,
                            &state_task.session,
                            &data_dir_archive,
                            &sid_task,
                        )
                        .await;
                        let db_sr = Arc::clone(&db_task);
                        let sid_sr = sid_task.clone();
                        let vault_sr = state_task.vault();
                        let broker_sr = Arc::clone(&state_task.session.secret_requests);
                        let rt_sr = Arc::clone(&realtime_task);
                        let _ = broker_sr
                            .cancel_pending_for_session(&db_sr, &rt_sr, &sid_sr, "session_archived")
                            .await;
                        let _ = run_db(&db_sr, move |db| {
                            let _ = crate::secret_requests::cleanup_session_secret_requests(
                                db,
                                vault_sr.as_deref(),
                                &sid_sr,
                            );
                            Ok(())
                        })
                        .await;
                        super::live_surface::cleanup_session_detached(
                            &state_task,
                            &sid_task,
                            "session_archived",
                            "Session archived; live surface closed.",
                        )
                        .await;
                        crate::held_queue::remove_queued_turn_wakes(
                            &state_task.session,
                            &sid_task,
                            &non_held_ids,
                        );
                        crate::completion_checks::abort_running_checks_if_stopped(
                            &db_task,
                            &state_task.session,
                        )
                        .await;
                    }
                    let sid_post = sid_task.clone();
                    let non_held_post = non_held_ids;
                    let session_post = session.clone();
                    let res = run_db(&db_task, move |db| {
                        if archive {
                            crate::held_queue::clear_provenance_for_turn_ids(
                                db,
                                &sid_post,
                                &non_held_post,
                            )?;
                        }
                        let session = crate::completion_checks::show_approved_commands_on_db(
                            db,
                            checks_enabled,
                            &data_dir_archive,
                            session_post,
                        );
                        let approved_repo = session
                            .project_id
                            .as_deref()
                            .and_then(|pid| db.get_project(pid).ok())
                            .map(|project| PathBuf::from(project.path));
                        let worktree = match session
                            .worktree_path
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| archive && !s.is_empty())
                        {
                            Some(_) if session.worktree_removed_at.is_some() => {
                                ArchivedWorktree::None
                            }
                            Some(_) if session.is_af_bound() => ArchivedWorktree::Skipped {
                                reason: "unapproved_repository",
                                message: "af-bound session worktrees are managed by af gc and were kept.",
                            },
                            Some(p) => match db.get_session_worktree_origin(&sid_post)? {
                                WorktreeOrigin::DeskCreated => ArchivedWorktree::DeskCreated {
                                    path: p.to_string(),
                                    probe: WorktreeIdentity::capture(Path::new(p)),
                                },
                                WorktreeOrigin::External => ArchivedWorktree::Skipped {
                                    reason: "external_origin",
                                    message: "This worktree was registered externally and was kept.",
                                },
                                WorktreeOrigin::Unknown => ArchivedWorktree::Skipped {
                                    reason: "unknown_origin",
                                    message: "This worktree was kept because its origin is unknown.",
                                },
                            },
                            None => ArchivedWorktree::None,
                        };
                        Ok((session, approved_repo, worktree))
                    })
                    .await;
                    let (updated_session, approved_repo, worktree) = match res {
                        Ok(tuple) => tuple,
                        Err(err) => {
                            sync_db_events_and_notify(&db_task, &realtime_task).await;
                            return Err(err);
                        }
                    };
                    session = updated_session;
                    let worktree_result = match worktree {
                        ArchivedWorktree::None => WorktreeRemovalOutcome::none(),
                        ArchivedWorktree::Skipped { reason, message } => {
                            WorktreeRemovalOutcome::skipped_with_reason(reason, message)
                        }
                        ArchivedWorktree::DeskCreated { .. } if terminal_was_open => {
                            WorktreeRemovalOutcome::kept_with_reason(
                                "open_terminal",
                                "A terminal was open when archiving started, so the worktree was kept",
                            )
                        }
                        ArchivedWorktree::DeskCreated {
                            probe: WorktreeProbe::Present(identity),
                            ..
                        } if had_open_turn && !identity.is_displaced() => {
                            WorktreeRemovalOutcome::kept_with_reason(
                                "active_session",
                                "Session or turn is still active",
                            )
                        }
                        ArchivedWorktree::DeskCreated { path, probe } => {
                            let cleanup = SessionWorktreeCleanup {
                                db: Arc::clone(&db_task),
                                realtime: Some(Arc::clone(&realtime_task)),
                                session_id: sid_task,
                                worktree_path: path,
                                intent: SessionCleanupIntent::Archive,
                                retirement: WorktreeRetirement {
                                    approved_repo_root: approved_repo,
                                    probe,
                                    lsp_manager: state_task.lsp_manager(),
                                },
                            }
                            .begin(Some(session_lease));
                            sync_db_events_and_notify(&db_task, &realtime_task).await;
                            match cleanup.await {
                                Ok(result) => {
                                    if let Some(updated) = result.session {
                                        session = updated;
                                    }
                                    result.outcome
                                }
                                Err(err) => WorktreeRemovalOutcome::failed(format!(
                                    "Worktree cleanup task stopped: {err}"
                                )),
                            }
                        }
                    };
                    sync_db_events_and_notify(&db_task, &realtime_task).await;
                    Ok::<_, DbError>((session, seq, worktree_result))
                });
                let (mut session, seq, worktree_result) = match archive_task.await {
                    Ok(Ok(tuple)) => tuple,
                    Ok(Err(err)) => return Some(db_error_response(err, &b1)),
                    Err(err) => {
                        return Some(db_error_response(
                            DbError::Io(std::io::Error::other(err.to_string())),
                            &b1,
                        ));
                    }
                };
                let refresh_autonomy = session.effective_autonomy.is_none();
                let session_value =
                    refresh_session_response_value(ctx, &mut session, &registry, refresh_autonomy)
                        .await;
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "session": session_value,
                        "worktree": worktree_result.to_json(),
                        "seq": seq
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        }
        return None;
    }

    if let Some(rest) = path.strip_prefix("/inbox/") {
        if let Some(raw_iid) = rest.strip_suffix("/pr-feedback/fix")
            && *method == Method::POST
        {
            return pr_feedback_fix::handle(raw_iid, ctx).await;
        }
        let scope = crate::routes_batch3::request_read_scope(ctx);
        if (rest == "dismiss" || rest == "restore") && *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let mut ids: Vec<String> = Vec::new();
            let single_id = body.get("id").and_then(Value::as_str);
            if let Some(id) = single_id {
                ids.push(id.to_string());
            }
            if let Some(arr) = body.get("ids").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        ids.push(s.to_string());
                    }
                }
            }
            let dismiss = rest == "dismiss";
            let work_tasks_enabled =
                crate::capability::pm_work_tasks_enabled_for_data_dir(Some(ctx.data_dir));
            let mut work_ids = Vec::new();
            let mut other_ids = Vec::with_capacity(ids.len());
            for id in ids {
                if work_tasks_enabled
                    && let Some((project_id, task_id)) =
                        af_desk_db::parse_work_run_failed_inbox_id(&id)
                {
                    work_ids.push((id.clone(), project_id.to_string(), task_id.to_string()));
                } else {
                    other_ids.push(id);
                }
            }
            let (ids, mut skipped_af_ids) = split_af_inbox_ids(other_ids);
            let (mut ids, held_ids) = crate::held_queue::split_held_inbox_ids(ids);
            if !held_ids.is_empty() {
                if crate::http_primitives::is_owner_approval_actor(ctx.actor) {
                    ids.extend(held_ids);
                } else if !dismiss
                    || single_id.is_some_and(af_desk_db::held_queue::is_held_inbox_id)
                {
                    return Some(ctx.err(
                        StatusCode::FORBIDDEN,
                        "owner_required",
                        "멈춘 말 알림은 소유자만 처리할 수 있어요.",
                    ));
                }
            }
            let board_json = if work_ids.is_empty() {
                None
            } else {
                af_desk_db::ProjectionReader::for_data_dir(ctx.data_dir).work_board_snapshot_json()
            };
            let res = run_db(ctx.db, move |db| {
                let allowed = scope.owned_in(db)?;
                let mut updated = if ids.is_empty() {
                    0
                } else if dismiss {
                    db.dismiss_open_inbox_items(&ids, allowed.as_deref())?
                } else {
                    db.reopen_dismissed_inbox_items(&ids, allowed.as_deref())?
                };
                let mut work_updated = 0;
                let mut work_skipped = Vec::new();
                if !work_ids.is_empty() {
                    let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                    let targets: Vec<af_desk_db::WorkRunFailedTarget> = work_ids
                        .into_iter()
                        .map(|(raw_id, mut project_id, task_id)| {
                            aliases.storage_id(&mut project_id);
                            af_desk_db::WorkRunFailedTarget {
                                raw_id,
                                project_id,
                                task_id,
                            }
                        })
                        .collect();
                    let (changed, skipped) = db.set_pm_work_failure_seen(
                        &targets,
                        dismiss,
                        allowed.as_deref(),
                        board_json.as_ref(),
                    )?;
                    work_updated = changed;
                    work_skipped = skipped;
                    updated += changed;
                }
                Ok::<_, af_desk_db::DbError>((updated, work_updated, work_skipped))
            })
            .await;
            return Some(match res {
                Ok((updated, work_updated, work_skipped)) => {
                    if work_updated > 0 {
                        ctx.realtime.notify_db_changed();
                    }
                    skipped_af_ids.extend(work_skipped);
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true, "updated": updated, "skippedAfIds": skipped_af_ids }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(raw_iid) = rest
            .strip_suffix("/resolve")
            .or_else(|| rest.strip_suffix("/retry"))
            && *method == Method::POST
        {
            let iid = try_decode_uri_component(raw_iid);
            if af_desk_db::held_queue::is_held_inbox_id(&iid)
                && !crate::http_primitives::is_owner_approval_actor(ctx.actor)
            {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "멈춘 말 알림은 소유자만 처리할 수 있어요.",
                ));
            }
            if is_af_inbox_id(&iid) {
                return Some(json_error_opts(
                    StatusCode::CONFLICT,
                    AF_INBOX_READ_ONLY_CODE,
                    &af_inbox_read_only_message(&iid),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        }
        if let Some(raw_iid) = rest.strip_suffix("/resolve")
            && *method == Method::POST
        {
            let iid = try_decode_uri_component(raw_iid);
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let status = match body.get("status") {
                None => "resolved",
                Some(Value::String(status)) if status == "resolved" => "resolved",
                Some(Value::String(status)) if status == "dismissed" => "dismissed",
                _ => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_input",
                        "Invalid inbox status",
                    ));
                }
            };
            let id = iid;
            let res = run_db(ctx.db, move |db| {
                let ids = vec![id.clone()];
                let count = db.mutate_inbox_items_in_projects(
                    &ids,
                    status,
                    Some(&body),
                    scope.owned_in(db)?.as_deref(),
                )?;
                if count == 0 {
                    return Err(af_desk_db::DbError::NotFound {
                        code: "inbox_item_not_found",
                        message: format!("Inbox item {id} not found"),
                    });
                }
                db.get_inbox_item(&id)
            })
            .await;
            return Some(match res {
                Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(raw_iid) = rest.strip_suffix("/retry")
            && *method == Method::POST
        {
            let id = try_decode_uri_component(raw_iid);
            let res = run_db(ctx.db, move |db| {
                db.retry_inbox_item(&id, scope.owned_in(db)?.as_deref())
            })
            .await;
            return Some(match res {
                Ok(item) => json_response_opts(StatusCode::OK, &item, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        return None;
    }

    if path.starts_with("/orchestration") {
        return handle_orchestration(method, path, ctx).await;
    }
    if path == "/conflicts" || path.starts_with("/conflicts/") {
        return handle_conflicts(method, path, ctx).await;
    }

    None
}

fn session_registry(db: &DeskDb, session: &SessionRecord) -> Result<Registry, DbError> {
    if session.project_id.is_some() {
        Registry::aliases(db)
    } else {
        Ok(Registry::default())
    }
}

fn account_switch_blocked_response(
    ctx: &Batch3Context<'_>,
    block_reason: &'static str,
    message: &str,
) -> Response<Full<Bytes>> {
    json_response_opts(
        StatusCode::CONFLICT,
        &json!({
            "error": {
                "code": "account_switch_blocked",
                "message": message,
                "blockReason": block_reason,
            }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

enum ExplicitAccountId {
    Omitted,
    NullOrEmpty,
    Value(String),
}

fn parse_explicit_account_id(body: &Value) -> Result<ExplicitAccountId, DbError> {
    match (body.get("accountId"), body.get("account_id")) {
        (None, None) => Ok(ExplicitAccountId::Omitted),
        (Some(v), None) | (None, Some(v)) => match v {
            Value::Null => Ok(ExplicitAccountId::NullOrEmpty),
            Value::String(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    Ok(ExplicitAccountId::NullOrEmpty)
                } else {
                    Ok(ExplicitAccountId::Value(trimmed.to_string()))
                }
            }
            _ => Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "accountId must be a string or null".to_string(),
            }),
        },
        (Some(_), Some(_)) => Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "Provide only one of accountId or account_id".to_string(),
        }),
    }
}

fn mobile_project_allowed_fail_closed(
    verified: Option<&crate::http_primitives::VerifiedMobileSession>,
    project_id: Option<&str>,
    registry: &Registry,
) -> bool {
    let Some(verified) = verified else {
        return false;
    };
    if verified.allowed_project_ids.is_empty() {
        return false;
    }
    project_id.is_some_and(|storage_pid| {
        let mut public_pid = storage_pid.to_string();
        registry.public_id(&mut public_pid);
        verified
            .allowed_project_ids
            .iter()
            .any(|p| p == storage_pid || *p == public_pid)
    })
}

struct DeferredSwitchAudit {
    actor_kind: String,
    device_id: Option<String>,
    provider: String,
    account_id: String,
    project_id: Option<String>,
    session_id: String,
}

enum PatchAccountOutcome {
    SwitchSession,
    Continue(Option<DeferredSwitchAudit>),
}

async fn account_change_in_patch(
    ctx: &Batch3Context<'_>,
    sid: &str,
    body: &Value,
) -> Result<PatchAccountOutcome, DbError> {
    let parsed = parse_explicit_account_id(body)?;
    let requested_owned = match parsed {
        ExplicitAccountId::Omitted => return Ok(PatchAccountOutcome::Continue(None)),
        ExplicitAccountId::NullOrEmpty => None,
        ExplicitAccountId::Value(id) => Some(id),
    };
    let requested = requested_owned.as_deref();
    let multi_account_enabled =
        crate::capability::misc::is_multi_account_login_available(None, Some(ctx.data_dir));
    let next_provider = body
        .get("provider")
        .map(|raw| raw.as_str().and_then(normalize_session_provider_id));
    let is_mobile_standard = ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD
        || ctx.actor.starts_with("mobile:standard:");
    let mut deferred_audit: Option<DeferredSwitchAudit> = None;
    if is_mobile_standard && requested.is_some() {
        let mobile_verified = ctx
            .bearer_token
            .and_then(|token| ctx.b2.verify_cds_token(token))
            .filter(|v| v.scope == crate::http_primitives::SCOPE_MOBILE_STANDARD);
        let sid_check = sid.to_string();
        let data_dir = ctx.data_dir.to_path_buf();
        let actor_label = ctx.actor.to_string();
        let device_id = mobile_verified.as_ref().map(|v| v.session_id.clone());
        let req_acc = requested_owned.clone();
        let next_prov_for_check = next_provider.clone();
        let current_check = run_db(ctx.db, move |db| {
            let current = db.get_session(&sid_check)?;
            let registry = session_registry(db, &current)?;
            let allow_setting =
                af_desk_db::read_mobile_allow_conversation_account_switch_from_dir(&data_dir);
            let project_allowed = mobile_project_allowed_fail_closed(
                mobile_verified.as_ref(),
                current.project_id.as_deref(),
                &registry,
            );
            if !allow_setting || !project_allowed {
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &actor_label,
                    device_id: device_id.as_deref(),
                    provider: &current.provider,
                    account_id: req_acc.as_deref(),
                    project_id: current.project_id.as_deref(),
                    session_id: Some(&sid_check),
                    action: "session_switch_account",
                    outcome: "denied",
                    reason_code: Some("mobile_account_switch_forbidden"),
                    auth_generation: None,
                });
                return Err(DbError::Forbidden {
                    code: "mobile_account_switch_forbidden",
                    message:
                        "Mobile conversation account switching is not permitted for this session"
                            .to_string(),
                });
            }
            let effective_provider_raw = next_prov_for_check
                .as_ref()
                .and_then(|p| p.as_deref())
                .unwrap_or(&current.provider);
            let effective_provider_norm = effective_provider_raw.trim().to_ascii_lowercase();
            let norm_prov = af_desk_db::normalize_provider_id(&effective_provider_norm);
            let Some(ref target_id) = req_acc else {
                return Ok(None);
            };
            let matched = db.get_provider_account(target_id).ok();
            let valid_active = matched.as_ref().is_some_and(|acc| {
                acc.get("enabled").and_then(Value::as_bool) == Some(true)
                    && acc.get("archivedAt").is_none_or(Value::is_null)
                    && acc
                        .get("providerKind")
                        .and_then(Value::as_str)
                        .is_some_and(|k| {
                            af_desk_db::normalize_provider_id(&k.trim().to_ascii_lowercase())
                                == norm_prov
                        })
            });
            if !valid_active {
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &actor_label,
                    device_id: device_id.as_deref(),
                    provider: norm_prov,
                    account_id: Some(target_id.as_str()),
                    project_id: current.project_id.as_deref(),
                    session_id: Some(&sid_check),
                    action: "session_switch_account",
                    outcome: "denied",
                    reason_code: Some("account_unavailable"),
                    auth_generation: None,
                });
                return Err(DbError::Conflict {
                    code: "account_unavailable",
                    message: format!(
                        "Selected account '{target_id}' is unavailable for '{norm_prov}'"
                    ),
                });
            }
            let is_sub_cli = matched
                .as_ref()
                .and_then(|acc| acc.get("authMode").and_then(Value::as_str))
                == Some("subscription_cli");
            if multi_account_enabled && is_sub_cli {
                let probes = crate::provider_secrets_store::read_probes_map(&data_dir);
                let ver_state = probes
                    .get(target_id.as_str())
                    .map(|p| p.effective_verification_state().to_string());
                let reject = match ver_state.as_deref() {
                    Some("verified") => None,
                    Some("needs_login") => Some((
                        "account_login_required",
                        format!("Account '{target_id}' requires official CLI login"),
                    )),
                    Some("unsupported") => Some((
                        "account_multi_login_unsupported",
                        format!("Multi-account isolation is unsupported for '{target_id}'"),
                    )),
                    _ => Some((
                        "account_identity_unverified",
                        format!("Account '{target_id}' identity is unverified"),
                    )),
                };
                if let Some((code, message)) = reject {
                    let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                        actor_kind: &actor_label,
                        device_id: device_id.as_deref(),
                        provider: norm_prov,
                        account_id: Some(target_id.as_str()),
                        project_id: current.project_id.as_deref(),
                        session_id: Some(&sid_check),
                        action: "session_switch_account",
                        outcome: "denied",
                        reason_code: Some(code),
                        auth_generation: None,
                    });
                    return Err(DbError::Conflict { code, message });
                }
            }
            let provider_changes = next_prov_for_check
                .as_ref()
                .and_then(|p| p.as_deref())
                .is_some_and(|next| {
                    normalize_session_provider_id(&current.provider).as_deref() != Some(next)
                });
            Ok(
                (provider_changes || !multi_account_enabled).then(|| DeferredSwitchAudit {
                    actor_kind: actor_label,
                    device_id,
                    provider: norm_prov.to_string(),
                    account_id: target_id.clone(),
                    project_id: current.project_id.clone(),
                    session_id: sid_check,
                }),
            )
        })
        .await;
        deferred_audit = current_check?;
    }
    if !multi_account_enabled {
        return Ok(PatchAccountOutcome::Continue(deferred_audit));
    }
    if next_provider == Some(None) {
        return Ok(PatchAccountOutcome::Continue(deferred_audit));
    }
    let sid = sid.to_string();
    let current = run_db(ctx.db, move |db| db.get_session(&sid)).await?;
    let provider_changes = next_provider
        .flatten()
        .is_some_and(|next| normalize_session_provider_id(&current.provider) != Some(next));
    if provider_changes || requested == current.account_id.as_deref() {
        return Ok(PatchAccountOutcome::Continue(deferred_audit));
    }
    let only_switch_fields = body.as_object().is_some_and(|fields| {
        fields.keys().all(|key| {
            matches!(
                key.as_str(),
                "accountId" | "account_id" | "provider" | "model" | "effort"
            )
        })
    });
    if only_switch_fields {
        return Ok(PatchAccountOutcome::SwitchSession);
    }
    Err(DbError::Conflict {
        code: "account_switch_new_session_required",
        message: "Changing the account starts a new conversation; change other fields separately"
            .to_string(),
    })
}

fn resolve_valid_project_default_account(
    db: &DeskDb,
    project_id: Option<&str>,
    norm_prov: &str,
) -> Option<String> {
    let default_acc_id = project_id
        .and_then(|pid| db.get_project(pid).ok())
        .and_then(|proj| proj.default_accounts.get(norm_prov).cloned())?;
    let acc = db.get_provider_account(&default_acc_id).ok()?;
    let active = acc.get("enabled").and_then(Value::as_bool) == Some(true)
        && acc.get("archivedAt").is_none_or(Value::is_null);
    let same_provider = acc
        .get("providerKind")
        .and_then(Value::as_str)
        .is_some_and(|k| {
            af_desk_db::normalize_provider_id(&k.trim().to_ascii_lowercase()) == norm_prov
        });
    (active && same_provider).then_some(default_acc_id)
}

async fn handle_session_switch_account(
    ctx: &Batch3Context<'_>,
    sid: String,
    patch: Option<Value>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let verify_mobile = || {
        if ctx.actor != "mobile:standard" {
            return Ok(None);
        }
        ctx.bearer_token
            .and_then(|token| ctx.b2.verify_cds_token(token))
            .filter(|v| v.scope == "mobile:standard")
            .map(Some)
            .ok_or_else(|| {
                Box::new(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Missing or invalid mobile session token",
                ))
            })
    };
    if ctx.actor == "mobile:readonly" {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile sessions cannot switch accounts",
        );
    }
    if let Err(response) = verify_mobile() {
        return *response;
    }
    let from_patch = patch.is_some();
    let body = match patch.map_or_else(|| ctx.parse_json_or_empty(), Ok) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if !body.is_object() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object",
        );
    }
    let account_id = match body.get("accountId").or_else(|| body.get("account_id")) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_account_id",
                "accountId must be a non-empty string",
            );
        }
    };
    let auto_switch_on_limit = match body.get("autoSwitchOnLimit") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(v)) => Some(*v),
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_settings_patch",
                "autoSwitchOnLimit must be a boolean",
            );
        }
    };
    let backup_account_ids = match body.get("backupAccountIds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => Some(Value::Array(arr.clone())),
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_settings_patch",
                "backupAccountIds must be an array",
            );
        }
    };
    let retry_prompt_present = match body.get("retryPrompt").or_else(|| body.get("lastPrompt")) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "retryPrompt must be a string",
            );
        }
    };
    let expected_version = match body.get("expectedVersion") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64() {
            Some(n) => Some(n),
            None => {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "expectedVersion must be an integer",
                );
            }
        },
    };
    let start_new_session = match body.get("startNewSession") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(v)) => Some(*v),
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "startNewSession must be a boolean",
            );
        }
    };
    let model = match body.get("model") {
        None => None,
        Some(Value::Null) => Some(Value::Null),
        Some(Value::String(s)) => Some(Value::String(s.clone())),
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_model",
                "model must be a string or null",
            );
        }
    };

    if auto_switch_on_limit == Some(true)
        || account_id.is_none()
        || backup_account_ids
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|arr| !arr.is_empty())
    {
        return ctx.err(
            StatusCode::CONFLICT,
            "account_auto_switch_forbidden",
            "Automatic subscription account switching is disabled; select an explicit account manually",
        );
    }
    if retry_prompt_present {
        return ctx.err(
            StatusCode::CONFLICT,
            "account_switch_retry_transfer_forbidden",
            "Transferring previous prompt or retry state across accounts is forbidden",
        );
    }

    let switch_lock = ctx.state.session_switch_lock(&sid);
    let Ok(_switch_guard) = switch_lock.try_lock() else {
        return account_switch_blocked_response(
            ctx,
            "switch_conflict",
            "Another account switch is already in progress for this conversation",
        );
    };
    if ctx
        .state
        .session
        .active_turns
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains_key(&sid))
    {
        return account_switch_blocked_response(ctx, "turn_running", "A turn is already active");
    }
    let lock = ctx.state.session_lock(&sid);
    let lock_guard = lock.lock().await;
    if ctx
        .state
        .session
        .active_turns
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains_key(&sid))
    {
        return account_switch_blocked_response(ctx, "turn_running", "A turn is already active");
    }
    let mobile_verified = match verify_mobile() {
        Ok(verified) => verified,
        Err(response) => return *response,
    };

    let effort = if body.get("effort").is_some() || body.get("model").is_some() {
        let sid_pre = sid.clone();
        let current = match run_db(ctx.db, move |db| {
            let current = db.get_session(&sid_pre)?;
            current.validate_wire_role()?;
            Ok(current)
        })
        .await
        {
            Ok(s) => s,
            Err(err) => return db_error_response(err, &b1),
        };
        let eff_provider = normalize_session_provider_id(&current.provider)
            .unwrap_or_else(|| current.provider.clone());
        let eff_model = match model.as_ref() {
            Some(Value::Null) => None,
            Some(Value::String(raw_m)) => Some(raw_m.trim())
                .filter(|t| !t.is_empty())
                .map(ToString::to_string),
            _ => current.model.clone(),
        };
        match body.get("effort") {
            Some(v) if v.is_null() => Some(Value::Null),
            Some(_) => {
                match ctx.validate_default_turn_effort(&body, &eff_provider, eff_model.as_deref()) {
                    Ok(af_desk_db::write_sessions::TurnEffortPatch::Set(n)) => {
                        Some(Value::String(n))
                    }
                    Ok(af_desk_db::write_sessions::TurnEffortPatch::Clear) => Some(Value::Null),
                    Ok(af_desk_db::write_sessions::TurnEffortPatch::Unchanged) => None,
                    Err(err) => return db_error_response(err, &b1),
                }
            }
            None if current.effort.as_deref().is_some_and(|e| {
                ctx.validate_default_turn_effort(
                    &json!({ "effort": e }),
                    &eff_provider,
                    eff_model.as_deref(),
                )
                .is_err()
            }) =>
            {
                Some(Value::Null)
            }
            None => None,
        }
    } else {
        None
    };

    let multi_account_available =
        crate::capability::misc::is_multi_account_login_available(None, Some(ctx.data_dir));
    let probes = crate::provider_secrets_store::read_probes_map(ctx.data_dir);
    let target_probe = account_id.as_deref().and_then(|aid| probes.get(aid));
    let target_verification_state =
        target_probe.map(|p| p.effective_verification_state().to_string());
    let target_isolation_unsupported = target_probe
        .and_then(|p| p.isolation_status.as_deref())
        .is_some_and(|s| s == "unsupported");

    let data_dir = ctx.data_dir.to_path_buf();
    let sid_db = sid.clone();
    let switch_host_mode = ctx.host_state.current_mode();
    let switch_provenance = crate::policy_shadow::TurnProvenance::for_actor(ctx.actor);
    let provider_update_switch = Arc::clone(&ctx.state.env.provider_update);
    let actor_label = ctx.actor.to_string();
    let mobile_device_id = mobile_verified.as_ref().map(|v| v.session_id.clone());
    let mobile_allowed_projects = mobile_verified
        .as_ref()
        .map(|v| v.allowed_project_ids.clone());

    let db_outcome = run_db(ctx.db, move |db| {
        let current = db.get_session(&sid_db)?;
        current.validate_wire_role()?;
        let registry = session_registry(db, &current)?;

        if let Some(ref allowed_projects) = mobile_allowed_projects {
            let allow_setting =
                af_desk_db::read_mobile_allow_conversation_account_switch_from_dir(&data_dir);
            let project_allowed = !allowed_projects.is_empty()
                && current.project_id.as_deref().is_some_and(|storage_pid| {
                    let mut public_pid = storage_pid.to_string();
                    registry.public_id(&mut public_pid);
                    allowed_projects
                        .iter()
                        .any(|p| p == storage_pid || *p == public_pid)
                });
            if !allow_setting || !project_allowed {
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &actor_label,
                    device_id: mobile_device_id.as_deref(),
                    provider: &current.provider,
                    account_id: account_id.as_deref(),
                    project_id: current.project_id.as_deref(),
                    session_id: Some(&sid_db),
                    action: "session_switch_account",
                    outcome: "denied",
                    reason_code: Some("mobile_account_switch_forbidden"),
                    auth_generation: None,
                });
                return Err(DbError::Forbidden {
                    code: "mobile_account_switch_forbidden",
                    message:
                        "Mobile conversation account switching is not permitted for this session"
                            .to_string(),
                });
            }
        }

        if multi_account_available || start_new_session == Some(true) {
            new_session_provider_id(&current.provider)?;
        }
        let effective_switch_model = match model.as_ref() {
            Some(Value::Null) => None,
            Some(Value::String(raw_m)) => Some(raw_m.as_str()),
            _ => current.model.as_deref(),
        };
        if let Some(req_model) = effective_switch_model {
            let settings = af_desk_db::read_settings_json(&data_dir);
            let raw =
                crate::session_runner::resolve_raw_session_autonomy_on_db(db, &settings, &current);
            let autonomy = crate::policy_shadow::build_session_autonomy_input(
                db,
                &settings,
                &current,
                &raw,
                Some(req_model),
                Some(switch_provenance),
            );
            let write_targets =
                crate::policy_shadow::resolve_session_write_targets_on_db(db, &current, &autonomy);
            let switch_policy_account = crate::policy_shadow::precheck_account(
                db,
                &current.provider,
                account_id.as_deref(),
            );
            if let Err(reason) = crate::policy_shadow::enforce_provider_policy(
                crate::policy_shadow::ProviderPolicyParams {
                    db,
                    data_dir: &data_dir,
                    host_mode: switch_host_mode,
                    scope_paused: false,
                    project_paused: false,
                    requested_provider: &current.provider,
                    requested_model: Some(req_model),
                    requested_account: switch_policy_account,
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_targets,
                    autonomy,
                },
            ) {
                return Err(crate::policy_shadow::stop_deny_db_error_for_account(
                    db,
                    &current.provider,
                    switch_policy_account,
                    reason,
                ));
            }
        }

        let updating = !current.is_af_bound()
            && provider_update_switch.is_provider_id_updating(&current.provider);
        let initiator_kind = if mobile_allowed_projects.is_some() {
            af_desk_db::UsageInitiatorKind::NonOwner
        } else {
            af_desk_db::UsageInitiatorKind::Owner
        };
        let input = crate::account_failover::ManualSwitchInput {
            account_id: account_id.clone(),
            auto_switch_on_limit,
            backup_account_ids,
            model,
            effort,
            retry_prompt_present,
            expected_version,
            start_new_session,
            multi_account_available,
            provider_update_in_progress: updating,
            target_verification_state,
            target_isolation_unsupported,
            accept_accounts_without_login: from_patch,
            initiator_kind,
        };
        if mobile_allowed_projects.is_some()
            && !af_desk_db::read_mobile_allow_conversation_account_switch_from_dir(&data_dir)
        {
            return Err(DbError::Forbidden {
                code: "mobile_account_switch_forbidden",
                message: "Mobile conversation account switching was disabled before commit"
                    .to_string(),
            });
        }
        match crate::account_failover::apply_manual_session_switch_on_db(
            db, &data_dir, &sid_db, input,
        ) {
            Ok(mut outcome) => {
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut outcome.session,
                );
                registry.session(&mut outcome.session);
                let session_value = serialize_session_with_host_login(db, &outcome.session)?;
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &actor_label,
                    device_id: mobile_device_id.as_deref(),
                    provider: &current.provider,
                    account_id: Some(&outcome.account_id),
                    project_id: current.project_id.as_deref(),
                    session_id: Some(&outcome.session.id),
                    action: "session_switch_account",
                    outcome: "allowed",
                    reason_code: None,
                    auth_generation: None,
                });
                Ok(Ok((outcome, session_value)))
            }
            Err(crate::account_failover::ManualSwitchError::Blocked {
                block_reason,
                message,
            }) => {
                let _ = db.record_account_audit(af_desk_db::AccountAuditInput {
                    actor_kind: &actor_label,
                    device_id: mobile_device_id.as_deref(),
                    provider: &current.provider,
                    account_id: account_id.as_deref(),
                    project_id: current.project_id.as_deref(),
                    session_id: Some(&sid_db),
                    action: "session_switch_account",
                    outcome: "blocked",
                    reason_code: Some(block_reason),
                    auth_generation: None,
                });
                Ok(Err((block_reason, message)))
            }
            Err(crate::account_failover::ManualSwitchError::Db(err)) => Err(err),
        }
    })
    .await;

    let (outcome, session_value) = match db_outcome {
        Ok(Ok(v)) => v,
        Ok(Err((block_reason, message))) => {
            return account_switch_blocked_response(ctx, block_reason, &message);
        }
        Err(err) => return db_error_response(err, &b1),
    };
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    drop(lock_guard);

    if from_patch {
        return json_response_opts(StatusCode::OK, &session_value, ctx.csp_host, ctx.skip_csp);
    }
    let mut payload = json!({
        "session": session_value,
        "switchedFromAccountId": outcome.switched_from_account_id,
        "accountId": outcome.account_id,
        "autoSwitchOnLimit": false,
        "turn": Value::Null,
    });
    if let Some(preserved_id) = outcome.preserved_source_session_id
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "preservedSourceSessionId".to_string(),
            Value::String(preserved_id),
        );
    }
    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

struct ForkPrecheck {
    source: SessionRecord,
    project: af_desk_db::ProjectRecord,
    resolved: Value,
    next_provider: String,
    next_plan_mode: bool,
    last_turn_id: Option<String>,
    checkpoint_index: Option<i64>,
    checkpoint_commit: Option<String>,
}

enum ForkOutcomeErr {
    Db(DbError),
    Http(StatusCode, &'static str, String),
    AgyReadOnly,
}

const FORK_CONFIRM_FORBIDDEN_FIELDS: &[&str] = &[
    "worktreePath",
    "worktree_path",
    "branch",
    "baseBranch",
    "base_branch",
    "cwd",
    "newSessionId",
    "new_session_id",
    "sessionId",
    "session_id",
    "repoTop",
    "repo_top",
    "sourceWorkdir",
    "source_workdir",
];

const FORK_CONFIRM_OPTION_FIELDS: &[&str] = &[
    "title",
    "provider",
    "model",
    "effort",
    "serviceTier",
    "service_tier",
    "autonomy",
    "planMode",
    "plan_mode",
    "blackbox",
    "startMeta",
    "start_meta",
    "purpose",
    "role",
    "turn_id",
    "accountId",
    "account_id",
];

fn parse_fork_turn_id(body: &Value) -> Result<Option<String>, (&'static str, &'static str)> {
    match body.get("turnId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Err(("invalid_request", "turnId must be a non-empty string"))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Some(_) => Err(("invalid_request", "turnId must be a string")),
    }
}

fn fork_turn_is_active(ctx: &Batch3Context<'_>, sid: &str) -> bool {
    ctx.state
        .session
        .active_turns
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains_key(sid))
}

async fn run_fork_precheck(
    ctx: &Batch3Context<'_>,
    sid: &str,
    body_pre: &Value,
    turn_id_pre: Option<&str>,
    top_blackbox_fork: bool,
    fork_actor_grant: af_protocol::policy::ElevationGrant,
) -> Result<ForkPrecheck, Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let db_task = Arc::clone(ctx.db);
    let sid_pre = sid.to_string();
    let data_dir_pre = ctx.data_dir.to_path_buf();
    let body_owned = body_pre.clone();
    let turn_id_owned = turn_id_pre.map(ToString::to_string);
    let precheck = run_db(&db_task, move |db| {
        let source = db.get_session(&sid_pre)?;
        source.validate_wire_role()?;
        if af_desk_db::settings::requested_session_provider(&body_owned).is_none() {
            new_session_provider_id(&source.provider)?;
        }
        let mut resolved = resolve_session_body_with_enabled_provider(
            db,
            &data_dir_pre,
            &source.role,
            source.project_id.as_deref(),
            Some(&source.provider),
            &body_owned,
        )?;
        let settings = af_desk_db::read_settings_json(&data_dir_pre);
        let next_provider = resolved
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&source.provider)
            .to_string();
        let next_role = resolved
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&source.role)
            .to_string();
        let (mut fork_input, fork_grant) = crate::policy_shadow::build_fork_session_autonomy_input(
            db,
            &settings,
            &source,
            &body_owned,
            &resolved,
            &next_role,
            fork_actor_grant,
        );
        let fork_blackbox = top_blackbox_fork
            || crate::policy_shadow::is_blackbox_start_meta(source.start_meta.as_ref());
        fork_input.is_blackbox |= fork_blackbox;
        let (clamped_fork, _) = af_protocol::policy::effective_autonomy(&fork_input);
        let next_autonomy = clamped_fork.as_str().to_string();
        if let Some(obj) = resolved.as_object_mut() {
            apply_start_meta_policy_fields(obj, None, fork_grant, fork_blackbox);
        }
        let next_plan_mode = resolved
            .get("planMode")
            .or_else(|| resolved.get("plan_mode"))
            .and_then(Value::as_bool)
            .unwrap_or(source.plan_mode);
        if crate::providers::is_agy_read_only_session_input(
            &data_dir_pre,
            &next_provider,
            &next_role,
            Some(&next_autonomy),
            next_plan_mode,
        ) {
            return Err(agy_ro_conflict_err());
        }
        if crate::session_runner::is_everyday_session_record(&source)
            || crate::turn_git_checkpoint::is_af_run_session(&source)
            || !source.role.eq_ignore_ascii_case("agent")
        {
            return Err(DbError::InvalidInput {
                code: "fork_unsupported",
                message: "Only git-backed agent sessions support fork".to_string(),
            });
        }
        if source.archived_at.is_some() || source.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Cannot fork an archived session".to_string(),
            });
        }
        let project = source
            .project_id
            .as_deref()
            .filter(|pid| !pid.trim().is_empty())
            .map(|pid| db.get_project(pid))
            .transpose()?;
        let Some(project) = project else {
            return Err(DbError::InvalidInput {
                code: "fork_unsupported",
                message: "Only git-backed agent sessions in a project support fork".to_string(),
            });
        };
        if project.archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "project_archived",
                message: "Cannot fork a session in an archived project".to_string(),
            });
        }
        let snapshot = db.load_derived_source_snapshot(&sid_pre)?;
        if source.status == "running" || source.status == "waiting" || snapshot.has_active_turn {
            return Err(DbError::Conflict {
                code: "turn_running",
                message: "Wait for the running or waiting turn to finish first".to_string(),
            });
        }
        db.ensure_session_worktree_available(&sid_pre)?;
        if db.worktree_was_replaced(&source)? {
            return Err(DbError::Conflict {
                code: "worktree_identity_mismatch",
                message: "Source worktree directory was replaced".to_string(),
            });
        }
        let turns = db.list_turns(&sid_pre)?;
        let last_turn_id = turns.last().map(|t| t.id.clone());
        let (checkpoint_index, checkpoint_commit) = if let Some(tid) = turn_id_owned.as_deref() {
            if !turns.iter().any(|t| t.id == tid) {
                return Err(DbError::InvalidInput {
                    code: "invalid_request",
                    message: format!("Turn '{tid}' does not belong to session '{sid_pre}'"),
                });
            }
            let checkpoints = db.list_session_checkpoints(&sid_pre)?;
            let Some(cp) = checkpoints
                .iter()
                .rev()
                .find(|c| c.turn_id.as_deref() == Some(tid))
            else {
                return Err(DbError::NotFound {
                    code: "checkpoint_not_found",
                    message: format!("No checkpoint recorded for turn '{tid}'"),
                });
            };
            (Some(cp.index), Some(cp.commit.clone()))
        } else {
            (None, None)
        };
        Ok(ForkPrecheck {
            source,
            project,
            resolved,
            next_provider,
            next_plan_mode,
            last_turn_id,
            checkpoint_index,
            checkpoint_commit,
        })
    })
    .await;
    match precheck {
        Ok(v) => Ok(v),
        Err(DbError::Conflict { code, .. })
            if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
        {
            Err(crate::providers::agy_read_only_unavailable_response(
                Some(ctx.data_dir),
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Err(err) => Err(db_error_response(err, &b1)),
    }
}

fn validate_fork_effort_and_service_tier(
    ctx: &Batch3Context<'_>,
    next_provider: &str,
    next_model: Option<&str>,
    body_has_effort: bool,
    req_effort: &Value,
    raw_service_tier: Option<&Value>,
) -> Result<
    (
        af_desk_db::write_sessions::TurnEffortPatch,
        af_desk_db::write_sessions::TurnServiceTierPatch,
    ),
    Response<Full<Bytes>>,
> {
    let b1 = ctx.as_batch1();
    let validated_effort = if body_has_effort {
        let effort_probe = json!({
            "provider": next_provider,
            "model": next_model,
            "effort": req_effort,
        });
        match crate::routes_batch3::validate_and_normalize_session_create_effort(
            ctx.model_discovery,
            &effort_probe,
        ) {
            Ok(patch) => patch,
            Err(err) => return Err(db_error_response(err, &b1)),
        }
    } else {
        af_desk_db::write_sessions::TurnEffortPatch::Unchanged
    };
    let validated_service_tier = if raw_service_tier.is_some() {
        match crate::session_runner::parse_provider_service_tier_patch(
            ctx.model_discovery,
            next_provider,
            next_model,
            raw_service_tier,
        ) {
            Ok(patch) => patch,
            Err(err) => return Err(db_error_response(err, &b1)),
        }
    } else {
        af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged
    };
    Ok((validated_effort, validated_service_tier))
}

fn fork_source_matches_preview(
    pre: &ForkPrecheck,
    entry: &crate::routes_batch3::derived_sessions::ForkPreviewEntry,
) -> bool {
    pre.source.project_id.as_deref() == Some(entry.source_project_id.as_str())
        && pre.source.provider == entry.source_provider
        && pre.source.model == entry.source_model
        && pre.source.role == entry.source_role
        && pre.source.branch == entry.source_branch_record
        && pre.source.cwd == entry.source_cwd
        && pre.source.worktree_path == entry.source_worktree_path
        && pre.project.default_branch == entry.project_default_branch
        && pre.checkpoint_index == entry.checkpoint_index
        && pre.checkpoint_commit == entry.checkpoint_commit
        && (entry.turn_id.is_some() || pre.last_turn_id == entry.source_last_turn_id)
}

struct ExecuteForkParams {
    sid: String,
    session_guard: tokio::sync::OwnedMutexGuard<()>,
    pre: ForkPrecheck,
    turn_id_task: Option<String>,
    new_session_id: String,
    next_model: Option<String>,
    validated_effort: af_desk_db::write_sessions::TurnEffortPatch,
    validated_service_tier: af_desk_db::write_sessions::TurnServiceTierPatch,
    fork_actor_grant: af_protocol::policy::ElevationGrant,
    expected_preview: Option<crate::routes_batch3::derived_sessions::ForkPreviewEntry>,
}

async fn execute_fork_detached(
    ctx: &Batch3Context<'_>,
    params: ExecuteForkParams,
) -> Response<Full<Bytes>> {
    let ExecuteForkParams {
        sid,
        session_guard,
        pre,
        turn_id_task,
        new_session_id,
        next_model,
        validated_effort,
        validated_service_tier,
        fork_actor_grant,
        expected_preview,
    } = params;
    let b1 = ctx.as_batch1();
    let db_task = Arc::clone(ctx.db);
    let realtime_task = Arc::clone(ctx.realtime);
    let shutdown_rx = ctx.state.subscribe_shutdown();
    let lease_timeout = ctx.state.workspace_write_lease_timeout();
    let data_dir = ctx.data_dir.to_path_buf();
    let checks_enabled = crate::completion_checks::is_feature_enabled(&ctx.state.session);
    let ForkPrecheck {
        source,
        project,
        resolved,
        next_provider,
        next_plan_mode,
        last_turn_id: _,
        checkpoint_index,
        checkpoint_commit,
    } = pre;
    let detached = tokio::spawn(async move {
        let _session_guard = session_guard;
        let cleanup_slot = Arc::new(std::sync::Mutex::new(
            None::<crate::routes_batch3::derived_sessions::ForkWorktreeCleanup>,
        ));
        let cleanup_for_inner = Arc::clone(&cleanup_slot);
        let db_inner = Arc::clone(&db_task);
        let data_dir_inner = data_dir.clone();
        let sid_inner = sid.clone();
        let turn_id_inner = turn_id_task.clone();
        let inner_res = tokio::spawn(async move {
            let prepared = {
                let expected_state = expected_preview.as_ref().map(|entry| {
                    crate::routes_batch3::derived_sessions::ForkExpectedState {
                        repo_top: &entry.repo_top,
                        source_dir_id: entry.source_dir_id,
                        source_branch: &entry.source_branch,
                        base_branch: &entry.base_branch,
                        base_commit: &entry.base_commit,
                        worktree_path: &entry.worktree_path,
                        branch: &entry.branch,
                        uncommitted_fingerprint: entry.uncommitted_fingerprint.as_deref(),
                        upstream_key: &entry.upstream_key,
                    }
                });
                crate::routes_batch3::derived_sessions::prepare_fork_worktree_detached(
                    crate::routes_batch3::derived_sessions::PrepareForkWorktreeParams {
                        data_dir: &data_dir_inner,
                        shutdown_rx,
                        lease_timeout,
                        source: &source,
                        project_default_branch: project.default_branch.as_deref(),
                        new_session_id: &new_session_id,
                        checkpoint_commit: checkpoint_commit.as_deref(),
                        expected: expected_state.as_ref(),
                        cleanup_slot: &cleanup_for_inner,
                    },
                )
                .await
                .map_err(|(s, c, m)| ForkOutcomeErr::Http(s, c, m))?
            };
            let cleanup_for_db = Arc::clone(&cleanup_for_inner);
            let sid_commit = sid_inner;
            let source_id_commit = source.id.clone();
            let project_id_commit = project.id.clone();
            let wt_str_commit = prepared.worktree_str;
            let branch_commit = prepared.branch;
            let base_branch_commit = prepared.base_branch;
            let fp_commit = prepared.fingerprint;
            let identity_commit = prepared.identity;
            let new_sid_commit = new_session_id;
            let turn_id_commit = turn_id_inner;
            let record_source_cutoff = turn_id_commit.is_none();
            let db_res = run_db(&db_inner, move |db| {
                let latest_source = db.get_session(&sid_commit)?;
                if latest_source.archived_at.is_some() || latest_source.status == "archived" {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: "Cannot fork an archived session".to_string(),
                    });
                }
                let latest_snapshot = db.load_derived_source_snapshot(&sid_commit)?;
                if latest_source.status == "running"
                    || latest_source.status == "waiting"
                    || latest_snapshot.has_active_turn
                {
                    return Err(DbError::Conflict {
                        code: "turn_running",
                        message: "Wait for the running or waiting turn to finish first".to_string(),
                    });
                }
                if let Some(entry) = expected_preview.as_ref() {
                    let latest_project = db.get_project(&project_id_commit)?;
                    if latest_project.archived_at.is_some() {
                        return Err(DbError::Conflict {
                            code: "project_archived",
                            message: "Cannot fork a session in an archived project".to_string(),
                        });
                    }
                    if latest_source.project_id.as_deref() != Some(entry.source_project_id.as_str())
                        || latest_source.provider != entry.source_provider
                        || latest_source.model != entry.source_model
                        || latest_source.role != entry.source_role
                        || latest_source.branch != entry.source_branch_record
                        || latest_source.cwd != entry.source_cwd
                        || latest_source.worktree_path != entry.source_worktree_path
                        || latest_project.default_branch != entry.project_default_branch
                    {
                        return Err(DbError::Conflict {
                            code: "stale_observation",
                            message: "Source session changed since preview; preview again"
                                .to_string(),
                        });
                    }
                    if entry.turn_id.is_none() {
                        let latest_last_turn_id =
                            db.list_turns(&sid_commit)?.last().map(|t| t.id.clone());
                        if latest_last_turn_id != entry.source_last_turn_id {
                            return Err(DbError::Conflict {
                                code: "stale_observation",
                                message: "Source conversation changed since preview; preview again"
                                    .to_string(),
                            });
                        }
                    }
                }
                if db.worktree_was_replaced(&latest_source)? {
                    return Err(DbError::Conflict {
                        code: "worktree_identity_mismatch",
                        message: "Source worktree directory was replaced".to_string(),
                    });
                }
                if identity_commit.binding() != crate::worktree_identity::PathBinding::Same
                    || identity_commit.fingerprint().as_deref() != Some(fp_commit.as_str())
                {
                    return Err(DbError::Conflict {
                        code: "worktree_identity_mismatch",
                        message: "Created worktree identity changed before session registration"
                            .to_string(),
                    });
                }
                let title = resolved
                    .get("title")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or_else(|| source.title.clone().map(|t| format!("{t} (fork)")));
                let body_autonomy = af_desk_db::settings::requested_autonomy(&resolved);
                let raw_body_meta = resolved
                    .get("startMeta")
                    .or_else(|| resolved.get("start_meta"));
                let body_explicit_flag = raw_body_meta
                    .and_then(|m| m.get("autonomyExplicit"))
                    .and_then(Value::as_bool);
                let source_explicit = source
                    .start_meta
                    .as_ref()
                    .and_then(|m| m.get("autonomyExplicit"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let (autonomy, autonomy_explicit) = if let Some(explicit) =
                    body_autonomy.filter(|_| body_explicit_flag != Some(false))
                {
                    (explicit.to_string(), true)
                } else if af_desk_db::models::is_read_only_chat(source.forked_from.as_ref()) {
                    ("read_only".to_string(), true)
                } else if source_explicit {
                    (source.autonomy.clone(), true)
                } else {
                    (
                        body_autonomy
                            .unwrap_or(source.autonomy.as_str())
                            .to_string(),
                        false,
                    )
                };
                let mut start_meta = af_desk_db::settings::with_autonomy_explicit_meta(
                    raw_body_meta,
                    autonomy_explicit,
                );
                if let Some(meta_obj) = start_meta.as_object_mut() {
                    if !meta_obj.contains_key("sessionMode")
                        && !meta_obj.contains_key("session_mode")
                        && let Some(mode) = source.session_mode.as_ref()
                    {
                        meta_obj.insert("sessionMode".to_string(), mode.clone());
                    }
                    if !meta_obj.contains_key("lens")
                        && let Some(lens) = source.lens.as_ref()
                    {
                        meta_obj.insert("lens".to_string(), lens.clone());
                    }
                    meta_obj.insert(
                        "workspaceMode".to_string(),
                        Value::String("worktree".to_string()),
                    );
                }
                let mut forked_from = json!({
                    "sessionId": source_id_commit,
                    "checkpoint": checkpoint_index,
                    "kind": "fork",
                });
                if let Some(tid) = turn_id_commit.as_deref() {
                    forked_from["turnId"] = Value::String(tid.to_string());
                }
                let effort_value = match &validated_effort {
                    af_desk_db::write_sessions::TurnEffortPatch::Set(v) => Some(v.as_str()),
                    af_desk_db::write_sessions::TurnEffortPatch::Clear => None,
                    af_desk_db::write_sessions::TurnEffortPatch::Unchanged => {
                        source.effort.as_deref()
                    }
                };
                let service_tier_value = match &validated_service_tier {
                    af_desk_db::write_sessions::TurnServiceTierPatch::Set(v) => Some(v.as_str()),
                    af_desk_db::write_sessions::TurnServiceTierPatch::Clear => None,
                    af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged => {
                        let same_target = next_provider == source.provider
                            && next_model.as_deref() == source.model.as_deref();
                        same_target
                            .then_some(source.service_tier.as_deref())
                            .flatten()
                    }
                };
                let create_input = json!({
                    "id": new_sid_commit,
                    "projectId": project_id_commit,
                    "role": source.role,
                    "parentSessionId": source.id,
                    "startedBy": { "kind": "user" },
                    "purpose": resolved
                        .get("purpose")
                        .and_then(Value::as_str)
                        .unwrap_or(&source.purpose),
                    "scope": source.scope,
                    "title": title,
                    "provider": next_provider,
                    "model": next_model.as_deref(),
                    "effort": effort_value,
                    "serviceTier": service_tier_value,
                    "autonomy": autonomy,
                    "planMode": next_plan_mode,
                    "startMeta": start_meta,
                    "status": "idle",
                    "cwd": wt_str_commit,
                    "worktreePath": wt_str_commit,
                    "branch": branch_commit,
                    "baseBranch": base_branch_commit,
                    "forkedFrom": forked_from,
                    "accountId": source.account_id,
                });
                let proof = af_desk_db::worktree_claims::CreatedWorktree {
                    session_id: new_sid_commit,
                    project_id: project_id_commit,
                    path: wt_str_commit,
                    fingerprint: fp_commit,
                };
                let registry = session_registry(db, &source)?;
                let (session, seq) = db.create_fork_session_with_worktree(
                    &af_desk_db::write_sessions::ForkWorktreeCreateRequest {
                        input: &create_input,
                        source_session_id: &source_id_commit,
                        record_source_cutoff,
                        branch: Some(&branch_commit),
                        base_branch: Some(&base_branch_commit),
                        initiator: af_desk_db::UsageInitiatorKind::from_grant(fork_actor_grant),
                        created: &proof,
                    },
                )?;
                *cleanup_for_db.lock().unwrap_or_else(|err| err.into_inner()) = None;
                let mut session = crate::completion_checks::show_approved_commands_on_db(
                    db,
                    checks_enabled,
                    &data_dir_inner,
                    session,
                );
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir_inner,
                    &mut session,
                );
                registry.session(&mut session);
                let session_id = session.id.clone();
                let session_value = serialize_session_with_host_login(db, &session)?;
                Ok((session_id, session_value, seq))
            })
            .await;
            match db_res {
                Ok(res) => Ok(res),
                Err(DbError::Conflict { code, .. })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    Err(ForkOutcomeErr::AgyReadOnly)
                }
                Err(err) => Err(ForkOutcomeErr::Db(err)),
            }
        })
        .await;
        match inner_res {
            Ok(Ok((session_id, session, seq))) => {
                sync_db_events_and_notify(&db_task, &realtime_task).await;
                Ok((session_id, session, seq))
            }
            Ok(Err(err)) => {
                let pending = cleanup_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if let Some(cleanup) = pending {
                    crate::routes_batch3::derived_sessions::cleanup_owned_fork_worktree(&cleanup)
                        .await;
                }
                Err(err)
            }
            Err(join_err) => {
                let pending = cleanup_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if let Some(cleanup) = pending {
                    crate::routes_batch3::derived_sessions::cleanup_owned_fork_worktree(&cleanup)
                        .await;
                }
                Err(ForkOutcomeErr::Http(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "worktree_setup_failed",
                    format!("Fork task failed: {join_err}"),
                ))
            }
        }
    });

    match detached.await {
        Ok(Ok((session_id, session, seq))) => json_response_opts(
            StatusCode::CREATED,
            &json!({
                "sessionId": session_id,
                "session": session,
                "seq": seq
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok(Err(ForkOutcomeErr::AgyReadOnly)) => {
            crate::providers::agy_read_only_unavailable_response(
                Some(ctx.data_dir),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Ok(Err(ForkOutcomeErr::Http(status, code, msg))) => {
            let safe = crate::routes_batch3::derived_sessions::sanitize_fork_error_message(
                &msg,
                ctx.install_token,
            );
            ctx.err(status, code, &safe)
        }
        Ok(Err(ForkOutcomeErr::Db(err))) => db_error_response(err, &b1),
        Err(join_err) => ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "worktree_setup_failed",
            &format!("Fork task failed: {join_err}"),
        ),
    }
}

async fn handle_session_fork(ctx: &Batch3Context<'_>, sid: String) -> Response<Full<Bytes>> {
    let mut body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let requested_turn_id = match parse_fork_turn_id(&body) {
        Ok(v) => v,
        Err((code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, code, msg),
    };
    let body_has_effort = body.get("effort").is_some();
    let req_effort = body.get("effort").cloned().unwrap_or(Value::Null);
    let raw_service_tier = body
        .get("serviceTier")
        .or_else(|| body.get("service_tier"))
        .cloned();
    let session_guard = ctx.state.session_lock(&sid).lock_owned().await;
    if fork_turn_is_active(ctx, &sid) {
        return ctx.err(
            StatusCode::CONFLICT,
            "turn_running",
            "Wait for the running or waiting turn to finish first",
        );
    }
    let fork_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let top_blackbox_fork = body.get("blackbox").and_then(Value::as_bool) == Some(true)
        || crate::policy_shadow::is_blackbox_start_meta(
            body.get("startMeta").or_else(|| body.get("start_meta")),
        );
    crate::policy_shadow::strip_client_policy_start_meta(&mut body);
    af_desk_db::settings::canonicalize_requested_autonomy(&mut body);
    let pre = match run_fork_precheck(
        ctx,
        &sid,
        &body,
        requested_turn_id.as_deref(),
        top_blackbox_fork,
        fork_actor_grant,
    )
    .await
    {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let next_model = pre
        .resolved
        .get("model")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| {
            (pre.next_provider == pre.source.provider)
                .then(|| pre.source.model.clone())
                .flatten()
        });
    let (validated_effort, validated_service_tier) = match validate_fork_effort_and_service_tier(
        ctx,
        &pre.next_provider,
        next_model.as_deref(),
        body_has_effort,
        &req_effort,
        raw_service_tier.as_ref(),
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    execute_fork_detached(
        ctx,
        ExecuteForkParams {
            sid,
            session_guard,
            pre,
            turn_id_task: requested_turn_id,
            new_session_id: new_uuid(),
            next_model,
            validated_effort,
            validated_service_tier,
            fork_actor_grant,
            expected_preview: None,
        },
    )
    .await
}

async fn handle_session_fork_preview(
    ctx: &Batch3Context<'_>,
    sid: String,
) -> Response<Full<Bytes>> {
    let mut body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if !body.is_object() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Request body must be a JSON object",
        );
    }
    let requested_turn_id = match parse_fork_turn_id(&body) {
        Ok(v) => v,
        Err((code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, code, msg),
    };
    let body_has_effort = body.get("effort").is_some();
    let req_effort = body.get("effort").cloned().unwrap_or(Value::Null);
    let raw_service_tier = body
        .get("serviceTier")
        .or_else(|| body.get("service_tier"))
        .cloned();
    if fork_turn_is_active(ctx, &sid) {
        return ctx.err(
            StatusCode::CONFLICT,
            "turn_running",
            "Wait for the running or waiting turn to finish first",
        );
    }
    let fork_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let top_blackbox_fork = body.get("blackbox").and_then(Value::as_bool) == Some(true)
        || crate::policy_shadow::is_blackbox_start_meta(
            body.get("startMeta").or_else(|| body.get("start_meta")),
        );
    crate::policy_shadow::strip_client_policy_start_meta(&mut body);
    af_desk_db::settings::canonicalize_requested_autonomy(&mut body);
    let pre = match run_fork_precheck(
        ctx,
        &sid,
        &body,
        requested_turn_id.as_deref(),
        top_blackbox_fork,
        fork_actor_grant,
    )
    .await
    {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let next_model = pre
        .resolved
        .get("model")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| {
            (pre.next_provider == pre.source.provider)
                .then(|| pre.source.model.clone())
                .flatten()
        });
    if let Err(resp) = validate_fork_effort_and_service_tier(
        ctx,
        &pre.next_provider,
        next_model.as_deref(),
        body_has_effort,
        &req_effort,
        raw_service_tier.as_ref(),
    ) {
        return resp;
    }
    let new_session_id = new_uuid();
    let plan = match crate::routes_batch3::derived_sessions::inspect_fork_plan_read_only(
        ctx.data_dir,
        &pre.source,
        pre.project.default_branch.as_deref(),
        &new_session_id,
        pre.checkpoint_commit.as_deref(),
    )
    .await
    {
        Ok(p) => p,
        Err((status, code, msg)) => {
            let safe = crate::routes_batch3::derived_sessions::sanitize_fork_error_message(
                &msg,
                ctx.install_token,
            );
            return ctx.err(status, code, &safe);
        }
    };
    let environment_id = crate::static_web::resolve_environment_id(Some(ctx.data_dir), "");
    let ingress = crate::routes_batch3::derived_sessions::fork_ingress_label(ctx.ingress_mode);
    let caller_binding = crate::routes_batch3::derived_sessions::fork_caller_binding(
        ctx.actor,
        ctx.bearer_token,
        ctx.ingress_mode,
    );
    let entry = crate::routes_batch3::derived_sessions::ForkPreviewEntry {
        caller_binding,
        source_session_id: sid.clone(),
        environment_id: environment_id.clone(),
        ingress,
        source_project_id: pre.project.id.clone(),
        source_provider: pre.source.provider.clone(),
        source_model: pre.source.model.clone(),
        source_role: pre.source.role.clone(),
        source_branch_record: pre.source.branch.clone(),
        source_cwd: pre.source.cwd.clone(),
        source_worktree_path: pre.source.worktree_path.clone(),
        source_last_turn_id: pre.last_turn_id.clone(),
        project_default_branch: pre.project.default_branch.clone(),
        turn_id: requested_turn_id.clone(),
        checkpoint_index: pre.checkpoint_index,
        checkpoint_commit: pre.checkpoint_commit.clone(),
        repo_top: plan.repo_top.clone(),
        source_dir_id: plan.source_dir_id,
        source_branch: plan.source_branch.clone(),
        base_branch: plan.base_branch.clone(),
        base_commit: plan.base_commit.clone(),
        new_session_id: new_session_id.clone(),
        worktree_path: plan.worktree_path.clone(),
        branch: plan.branch.clone(),
        uncommitted_fingerprint: plan.uncommitted.fingerprint_sha256.clone(),
        upstream_key: plan.upstream.comparison_key(),
        resolved_body: body,
        body_has_effort,
        req_effort,
        raw_service_tier,
        top_blackbox_fork,
        expires_at: std::time::Instant::now(),
    };
    let (preview_token, expires_at) = ctx.state.fork_previews.issue(entry);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "previewToken": preview_token,
            "expiresAt": expires_at,
            "server": {
                "environmentId": environment_id,
                "ingress": ingress,
            },
            "source": {
                "sessionId": sid,
                "worktreePath": plan.repo_top.to_string_lossy(),
                "branch": plan.source_branch,
                "headCommit": plan.head_commit,
                "turnId": requested_turn_id,
                "checkpointIndex": pre.checkpoint_index,
                "checkpointCommit": pre.checkpoint_commit,
                "busy": plan.busy,
                "busyRule": plan.busy_rule,
            },
            "target": {
                "sessionId": new_session_id,
                "worktreePath": plan.worktree_path.to_string_lossy(),
                "branch": plan.branch,
                "baseBranch": plan.base_branch,
                "baseCommit": plan.base_commit,
                "baseCommitKind": plan.base_commit_kind,
                "destinationExists": false,
            },
            "uncommitted": plan.uncommitted.to_json(),
            "upstream": plan.upstream.to_json(),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_session_fork_confirm(
    ctx: &Batch3Context<'_>,
    sid: String,
) -> Response<Full<Bytes>> {
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(obj) = body.as_object() else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Request body must be a JSON object",
        );
    };
    for key in FORK_CONFIRM_FORBIDDEN_FIELDS {
        if obj.contains_key(*key) {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Client cannot supply fork target paths or session identifiers",
            );
        }
    }
    let Some(token) = obj
        .get("previewToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "previewToken must be a non-empty string",
        );
    };
    for key in FORK_CONFIRM_OPTION_FIELDS {
        if obj.contains_key(*key) {
            return ctx.err(
                StatusCode::CONFLICT,
                "stale_observation",
                "Fork options must be supplied to fork-preview, not overridden on confirm",
            );
        }
    }
    for key in obj.keys() {
        if key != "previewToken" && key != "turnId" {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Unexpected field in fork-confirm request",
            );
        }
    }
    let has_turn_id = obj.contains_key("turnId");
    let body_turn_id = match parse_fork_turn_id(&body) {
        Ok(v) => v,
        Err((code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, code, msg),
    };
    let session_guard = ctx.state.session_lock(&sid).lock_owned().await;
    let caller_binding = crate::routes_batch3::derived_sessions::fork_caller_binding(
        ctx.actor,
        ctx.bearer_token,
        ctx.ingress_mode,
    );
    let Some(entry) = ctx.state.fork_previews.claim(&token, &caller_binding, &sid) else {
        return ctx.err(
            StatusCode::CONFLICT,
            "stale_observation",
            "Fork preview token is missing, expired, already used, or does not match this session and caller",
        );
    };
    if has_turn_id && body_turn_id != entry.turn_id {
        return ctx.err(
            StatusCode::CONFLICT,
            "stale_observation",
            "turnId does not match the previewed fork request",
        );
    }
    if fork_turn_is_active(ctx, &sid) {
        return ctx.err(
            StatusCode::CONFLICT,
            "turn_running",
            "Wait for the running or waiting turn to finish first",
        );
    }
    let environment_id = crate::static_web::resolve_environment_id(Some(ctx.data_dir), "");
    let ingress = crate::routes_batch3::derived_sessions::fork_ingress_label(ctx.ingress_mode);
    if environment_id != entry.environment_id || ingress != entry.ingress {
        return ctx.err(
            StatusCode::CONFLICT,
            "stale_observation",
            "Execution server changed since preview; preview again",
        );
    }
    let fork_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let pre = match run_fork_precheck(
        ctx,
        &sid,
        &entry.resolved_body,
        entry.turn_id.as_deref(),
        entry.top_blackbox_fork,
        fork_actor_grant,
    )
    .await
    {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if !fork_source_matches_preview(&pre, &entry) {
        return ctx.err(
            StatusCode::CONFLICT,
            "stale_observation",
            "Source session state changed since preview; preview again",
        );
    }
    let next_model = pre
        .resolved
        .get("model")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or_else(|| {
            (pre.next_provider == pre.source.provider)
                .then(|| pre.source.model.clone())
                .flatten()
        });
    let (validated_effort, validated_service_tier) = match validate_fork_effort_and_service_tier(
        ctx,
        &pre.next_provider,
        next_model.as_deref(),
        entry.body_has_effort,
        &entry.req_effort,
        entry.raw_service_tier.as_ref(),
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let turn_id_task = entry.turn_id.clone();
    let new_session_id = entry.new_session_id.clone();
    execute_fork_detached(
        ctx,
        ExecuteForkParams {
            sid,
            session_guard,
            pre,
            turn_id_task,
            new_session_id,
            next_model,
            validated_effort,
            validated_service_tier,
            fork_actor_grant,
            expected_preview: Some(entry),
        },
    )
    .await
}

const SIDE_CHAT_QUESTION_MAX_CHARS: usize = 16_000;

async fn handle_session_side_chat(ctx: &Batch3Context<'_>, sid: String) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if !body.is_object() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected a JSON object",
        );
    }
    let question = match body.get("question") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.chars().count() > SIDE_CHAT_QUESTION_MAX_CHARS {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Side chat question exceeds maximum length",
                );
            }
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Field 'question' must be a string",
            );
        }
    };
    let turn_id_ref = match body.get("turnId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Field 'turnId' must be a non-empty string",
            );
        }
    };

    let data_dir_side = ctx.data_dir.to_path_buf();
    let host_mode_side = ctx.host_state.current_mode();
    let sid_create = sid.clone();
    let question_for_create = question.clone();
    let turn_id_for_create = turn_id_ref.clone();
    let side_actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let provider_update_side = Arc::clone(&ctx.state.env.provider_update);
    let checks_enabled = crate::completion_checks::is_feature_enabled(&ctx.state.session);
    let create_res = run_db(ctx.db, move |db| {
        let source = db.get_session(&sid_create)?;
        source.validate_wire_role()?;
        if source.archived_at.is_some() || source.status == "archived" {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: "Cannot start a side chat on an archived session".to_string(),
            });
        }
        new_session_provider_id(&source.provider)?;
        let norm_provider = normalize_session_provider_id(&source.provider)
            .unwrap_or_else(|| source.provider.clone());
        let norm_provider = if question_for_create.is_some() {
            let settings = af_desk_db::read_settings_json(&data_dir_side);
            let side_autonomy = crate::policy_shadow::build_side_chat_autonomy_input(
                &settings,
                side_actor_grant,
                &norm_provider,
                source.model.as_deref(),
            );
            let side_policy_account = crate::policy_shadow::precheck_account(
                db,
                &norm_provider,
                source.account_id.as_deref(),
            );
            let policy_enforced = crate::policy_shadow::enforce_provider_policy(
                crate::policy_shadow::ProviderPolicyParams {
                    db,
                    data_dir: &data_dir_side,
                    host_mode: host_mode_side,
                    scope_paused: false,
                    project_paused: false,
                    requested_provider: &norm_provider,
                    requested_model: source.model.as_deref(),
                    requested_account: side_policy_account,
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                    autonomy: side_autonomy,
                },
            )
            .map_err(|reason| {
                crate::policy_shadow::stop_deny_db_error_for_account(
                    db,
                    &norm_provider,
                    side_policy_account,
                    reason,
                )
            })?;
            if provider_update_side
                .is_provider_id_updating(&policy_enforced.resolved_model.provider)
            {
                return Err(crate::provider_update::provider_update_in_progress_db_error());
            }
            policy_enforced.resolved_model.provider
        } else {
            let disabled = read_disabled_providers(&data_dir_side);
            if is_provider_disabled(&norm_provider, &disabled) {
                return Err(DbError::Conflict {
                    code: "provider_disabled",
                    message: format!(
                        "Provider '{norm_provider}' is disabled in Settings -> Providers"
                    ),
                });
            }
            norm_provider
        };
        if crate::providers::is_agy_read_only_session_input(
            &data_dir_side,
            &norm_provider,
            "agent",
            Some("read_only"),
            false,
        ) {
            return Err(agy_ro_conflict_err());
        }
        let mut req_body = serde_json::Map::new();
        req_body.insert("provider".to_string(), Value::String(norm_provider));
        if let Some(q) = question_for_create {
            req_body.insert("question".to_string(), Value::String(q));
        }
        if let Some(tid) = turn_id_for_create {
            req_body.insert("turnId".to_string(), Value::String(tid));
        }
        let registry = session_registry(db, &source)?;
        let (session, seq) = db.create_side_chat_session(
            &sid_create,
            &Value::Object(req_body),
            af_desk_db::UsageInitiatorKind::from_grant(side_actor_grant),
        )?;
        let mut session = crate::completion_checks::show_approved_commands_on_db(
            db,
            checks_enabled,
            &data_dir_side,
            session,
        );
        crate::policy_shadow::populate_session_effective_autonomy_on_db(
            db,
            &data_dir_side,
            &mut session,
        );
        Ok((session, seq, registry))
    })
    .await;

    let (mut side_session, mut seq, registry) = match create_res {
        Ok(result) => result,
        Err(DbError::Conflict { code, .. })
            if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
        {
            return crate::providers::agy_read_only_unavailable_response(
                Some(ctx.data_dir),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };

    if let Some(q) = question {
        let lock = ctx.state.session_lock(&side_session.id);
        let _guard = lock.lock().await;
        let child_id = side_session.id.clone();
        let prompt_for_db = q.clone();
        let side_turn_prov = crate::policy_shadow::TurnProvenance::for_actor(ctx.actor);
        let data_dir_side_turn = ctx.data_dir.to_path_buf();
        let turn_res = run_db(ctx.db, move |db| {
            let last_key = crate::policy_shadow::last_turn_provenance_key(&child_id);
            let last_val = side_turn_prov.encode();
            let last_prov = af_desk_db::write_sessions::LastTurnProvenanceWrite {
                key: &last_key,
                value: &last_val,
            };
            let turn_val = db.append_session_turn_message_with_provenance(
                &child_id,
                "messages",
                &json!({ "text": prompt_for_db }),
                TurnOrigin::Owner,
                &last_prov,
            )?;
            let mut refreshed = db.get_session(&child_id)?;
            crate::policy_shadow::populate_session_effective_autonomy_on_db(
                db,
                &data_dir_side_turn,
                &mut refreshed,
            );
            Ok((refreshed, turn_val))
        })
        .await;
        match turn_res {
            Ok((refreshed, turn_val)) => {
                side_session = refreshed;
                seq = turn_val.get("seq").and_then(Value::as_i64).unwrap_or(seq);
                let thread_id = turn_val
                    .get("threadId")
                    .and_then(Value::as_str)
                    .unwrap_or(&side_session.id)
                    .to_string();
                let turn_id = turn_val
                    .get("turnId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                if turn_val.get("duplicate").and_then(Value::as_bool) != Some(true) {
                    crate::session_runner::spawn_session_turn_with_provenance(
                        SpawnTurnParams {
                            db: Arc::clone(ctx.db),
                            state: Arc::clone(&ctx.state.session),
                            realtime: Arc::clone(ctx.realtime),
                            data_dir: ctx.data_dir.to_path_buf(),
                            session: side_session.clone(),
                            thread_id,
                            turn_id,
                            prompt: q,
                            attachments: Vec::new(),
                            is_queued_recovery: false,
                            turn_wake: None,
                        },
                        crate::policy_shadow::TurnProvenance::for_actor(ctx.actor),
                    );
                }
            }
            Err(err) => return db_error_response(err, &b1),
        }
    } else {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }

    registry.session(&mut side_session);
    let session_value = serialize_session_with_host_login_async(ctx, &side_session).await;
    json_response_opts(
        StatusCode::CREATED,
        &json!({
            "sessionId": side_session.id,
            "session": session_value,
            "seq": seq
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn queued_input(body: Value) -> Value {
    let Some(mut input) = body.get("input").cloned() else {
        return body;
    };
    if let Some(fields) = input.as_object_mut() {
        if let Some(material) = body.get(MATERIAL_REF_KEY) {
            fields
                .entry(MATERIAL_REF_KEY)
                .or_insert_with(|| material.clone());
        }
        if let Some(effort) = body.get("effort") {
            fields.entry("effort").or_insert_with(|| effort.clone());
        }
        if !fields.contains_key("serviceTier")
            && !fields.contains_key("service_tier")
            && let Some(tier) = body.get("serviceTier").or_else(|| body.get("service_tier"))
        {
            fields.insert("serviceTier".to_string(), tier.clone());
        }
    }
    input
}

fn lift_queue_metadata(
    body: &Value,
    raw_input: &mut Value,
    include_cmid: bool,
) -> Result<(), DbError> {
    let top_cmid = include_cmid
        .then(|| {
            body.get("clientMessageId")
                .or_else(|| body.get("client_message_id"))
                .cloned()
        })
        .flatten();
    let top_quote_refs = body.get("quoteRefs").cloned();
    let top_exclude_memory_ids = body.get("excludeMemoryIds").cloned();
    let top_effort = body.get("effort").cloned();
    let top_service_tier = body
        .get("serviceTier")
        .or_else(|| body.get("service_tier"))
        .cloned();
    if let Some(raw_quotes) = top_quote_refs.as_ref().filter(|v| !v.is_null()) {
        af_desk_db::conversation_recall::parse_and_validate_quote_refs(raw_quotes)?;
    }
    if top_exclude_memory_ids.is_some() {
        af_desk_db::approved_recall::parse_exclude_memory_ids(top_exclude_memory_ids.as_ref())?;
    }
    let has_metadata = top_cmid.is_some()
        || top_quote_refs.is_some()
        || top_exclude_memory_ids.is_some()
        || top_effort.is_some()
        || top_service_tier.is_some();
    if has_metadata && let Value::String(text) = raw_input.clone() {
        *raw_input = json!({ "text": text });
    }
    if let Some(obj) = raw_input.as_object_mut() {
        if let Some(cmid) = top_cmid {
            obj.entry("clientMessageId".to_string()).or_insert(cmid);
        }
        if let Some(qr) = top_quote_refs {
            obj.entry("quoteRefs".to_string()).or_insert(qr);
        }
        if let Some(ex) = top_exclude_memory_ids {
            obj.entry("excludeMemoryIds".to_string()).or_insert(ex);
        }
        if let Some(effort) = top_effort {
            obj.entry("effort".to_string()).or_insert(effort);
        }
        if !obj.contains_key("serviceTier")
            && !obj.contains_key("service_tier")
            && let Some(tier) = top_service_tier
        {
            obj.insert("serviceTier".to_string(), tier);
        }
    }
    Ok(())
}

async fn handle_queue(
    method: &Method,
    sid: String,
    qrest: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let queue_recall_scope = match crate::routes_batch3::recall_scope_for_request(ctx) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    let b1 = ctx.as_batch1();
    let is_write = matches!(*method, Method::POST | Method::PATCH | Method::DELETE);
    let sid_role_check = sid.clone();
    let queue_session = match run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_role_check)?;
        session.validate_wire_role()?;
        if is_write {
            super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_role_check)?;
        }
        Ok(session)
    })
    .await
    {
        Ok(session) => session,
        Err(err) => return Some(db_error_response(err, &b1)),
    };
    if qrest.is_empty() && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        if let Err(err) = af_desk_db::write_sessions::reject_reserved_client_message_id(&body) {
            return Some(db_error_response(err, &b1));
        }
        let sender = body
            .get("sender")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        if let Err(err) =
            check_queued_team_command(&queue_session, &queue_session.provider, &body, "queue")
        {
            return Some(db_error_response(err, &b1));
        }
        let body_meta = body.clone();
        let mut raw_input = queued_input(body);
        if let Err(err) = lift_queue_metadata(&body_meta, &mut raw_input, true) {
            return Some(db_error_response(err, &b1));
        }
        if let Err(err) = af_desk_db::write_sessions::reject_reserved_client_message_id(&raw_input)
        {
            return Some(db_error_response(err, &b1));
        }
        let sender_device = match super::queued_turns::verified_sender_device_for_ctx(ctx) {
            Ok(device) => device,
            Err(err) => return Some(super::queued_turns::mobile_verify_error_response(ctx, err)),
        };
        if let Err(resp) = accept_session_material(ctx, &mut raw_input, &sid).await {
            return Some(*resp);
        }
        let data_dir = ctx.data_dir.to_path_buf();
        let sid_att = sid.clone();
        let ingest_res = tokio::task::spawn_blocking(move || {
            stage_session_uploads(&data_dir, &sid_att, &raw_input)
        })
        .await;
        let (input, saved_attachments) = match ingest_res {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => return Some(ctx.err(err.status, err.code, &err.message)),
            Err(err) => {
                return Some(ctx.err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    &err.to_string(),
                ));
            }
        };
        let data_dir_for_db = ctx.data_dir.to_path_buf();
        let actor_for_quotes = ctx.actor.to_string();
        let quote_scope = queue_recall_scope.clone();
        let sent_by = crate::policy_shadow::TurnProvenance::for_actor(ctx.actor);
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let lock = ctx.state.session_lock(&sid);
        let _guard = lock.lock().await;
        let res = run_db(ctx.db, move |db| {
            let mut input_checked = input;
            let session = db.get_session(&sid)?;
            check_queued_team_command(&session, &session.provider, &input_checked, "queue")?;
            if let Err(recall_err) =
                crate::conversation_recall::validate_and_prepare_session_message_quotes_on_db(
                    db,
                    &data_dir_for_db,
                    &actor_for_quotes,
                    &quote_scope,
                    &sid,
                    &mut input_checked,
                )
            {
                return Ok(Err(recall_err));
            }
            let mut pending = saved_attachments;
            let _ = resolve_and_assign_body_attachments_on_db(
                &mut input_checked,
                &data_dir_for_db,
                db,
                pending.files_mut(),
            )
            .map_err(attachment_error_to_db_error)?;
            let prepared_artifacts = pending.prepare_artifact_registrations(&data_dir_for_db);
            let now_ms = chrono::Utc::now().timestamp_millis();
            let new_ids = pending.artifact_ids();
            let mut added = false;
            let mut register_on_tx =
                |tx: &af_desk_db::rusqlite::Connection| -> Result<(), DbError> {
                    if prepared_artifacts.is_empty() {
                        return Ok(());
                    }
                    let project_id: Option<String> = tx
                        .query_row(
                            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                            [&sid],
                            |r| r.get(0),
                        )
                        .ok()
                        .flatten();
                    register_saved_attachments_as_artifacts_on_tx(
                        tx,
                        project_id.as_deref(),
                        Some(&sid),
                        None,
                        None,
                        &prepared_artifacts,
                        now_ms,
                    )
                };
            let result = db.enqueue_session_message_with_sender_on_tx(
                &sid,
                &input_checked,
                sender.as_deref(),
                &new_ids,
                sender_device.as_ref(),
                af_desk_db::write_sessions::SessionQueueHooks {
                    on_tx: Some(&mut register_on_tx),
                    publish: Some(&mut || {
                        added = true;
                        pending.publish()
                    }),
                },
            )?;
            let _saved_attachments = pending.finish();
            if added {
                crate::policy_shadow::remember_turn_sender_db(db, &sid, &result.0.id, sent_by);
            }
            Ok(Ok(result))
        })
        .await;
        if matches!(res, Ok(Ok(_))) {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(match res {
            Ok(Ok((created, messages))) => json_response_opts(
                StatusCode::CREATED,
                &json!({
                    "message": crate::held_queue::shape_queued_message_json(&created, is_owner),
                    "messages": crate::held_queue::shape_queued_messages_json(&messages, is_owner),
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Ok(Err(recall_err)) => recall_err.into_response(ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    let msg_part = qrest.strip_prefix('/')?;
    let deliver = msg_part.strip_suffix("/deliver");
    if let Some(mid) = deliver.or_else(|| msg_part.strip_suffix("/send-now"))
        && *method == Method::POST
    {
        let mut guard = Some(ctx.state.session_lock(&sid).lock_owned().await);
        if deliver.is_some()
            && let Some(response) = super::queued_turns::deliver(ctx, &sid, mid, &mut guard).await
        {
            return Some(response);
        }
        let _guard = guard;
        if let Some(turn_id) = af_desk_db::write_sessions::queued_owner_turn_id(mid) {
            return Some(super::queued_turns::send_now(ctx, sid, mid, turn_id).await);
        }
        if let Err(err) = super::queued_turns::verified_sender_device_for_ctx(ctx) {
            return Some(super::queued_turns::mobile_verify_error_response(ctx, err));
        }
        if let Some(denied) =
            super::queued_turns::refuse_unless_owner_or_phone_queued_message(ctx, &sid, mid, false)
                .await
        {
            return Some(denied);
        }
        if let Some(denied) =
            super::queued_turns::refuse_unless_owner_or_phone(ctx, &sid, mid, method, true).await
        {
            return Some(denied);
        }
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        if let Some(denied) = super::queued_turns::in_flight(ctx, &sid, mid) {
            return Some(denied);
        }
        let mid_peek = mid.to_string();
        let sid_peek = sid.clone();
        let data_dir_peek = ctx.data_dir.to_path_buf();
        let host_mode_peek = ctx.host_state.current_mode();
        let clicked_by = crate::policy_shadow::TurnProvenance::for_actor(ctx.actor);
        let provider_update_peek = Arc::clone(&ctx.state.env.provider_update);
        let (peeked, rights) = match run_db(ctx.db, move |db| {
            let current = db.get_session(&sid_peek)?;
            if db.is_session_or_project_archived(&sid_peek)? {
                let code = if current.archived_at.is_some()
                    || current.status.eq_ignore_ascii_case("archived")
                {
                    if matches!(current.role.as_str(), "orchestrator" | "pm") {
                        "role_session_archived"
                    } else {
                        "session_archived"
                    }
                } else {
                    "project_archived"
                };
                return Err(DbError::Conflict {
                    code,
                    message: format!("Session {sid_peek} or its project is archived"),
                });
            }
            let queued = db.peek_queued_message(&sid_peek, &mid_peek)?;
            let rights = super::queued_turns::send_now_rights(db, &sid_peek, &mid_peek, clicked_by);
            super::queued_turns::check_send_now(
                db,
                &data_dir_peek,
                host_mode_peek,
                &provider_update_peek,
                &current,
                &queued.input,
                &super::queued_turns::SendNowAs {
                    selected: None,
                    provenance: rights,
                },
            )?;
            Ok((queued, rights))
        })
        .await
        {
            Ok(found) => found,
            Err(DbError::Conflict { code, .. })
                if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                return Some(crate::providers::agy_read_only_unavailable_response(
                    Some(ctx.data_dir),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let queued_material = peeked.input.get(MATERIAL_REF_KEY).cloned();
        let mut steer_body = json!({ "input": peeked.input });
        if let Some(material) = queued_material {
            steer_body[MATERIAL_REF_KEY] = material;
        }
        let effort_patch = if steer_body.get("effort").is_some()
            || steer_body
                .get("input")
                .and_then(|v| v.get("effort"))
                .is_some()
        {
            let sid_lookup = sid.clone();
            let current = match run_db(ctx.db, move |db| db.get_session(&sid_lookup)).await {
                Ok(sess) => sess,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            match ctx.validate_default_turn_effort(
                &steer_body,
                &current.provider,
                current.model.as_deref(),
            ) {
                Ok(patch) => patch,
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else {
            af_desk_db::write_sessions::TurnEffortPatch::Unchanged
        };
        let raw_steer_service_tier = steer_body
            .get("serviceTier")
            .or_else(|| steer_body.get("service_tier"))
            .or_else(|| {
                steer_body
                    .get("input")
                    .and_then(|v| v.get("serviceTier").or_else(|| v.get("service_tier")))
            });
        let service_tier_patch = if raw_steer_service_tier.is_some() {
            let sid_lookup = sid.clone();
            let current = match run_db(ctx.db, move |db| db.get_session(&sid_lookup)).await {
                Ok(s) => s,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            match crate::session_runner::parse_provider_service_tier_patch(
                ctx.model_discovery,
                &current.provider,
                current.model.as_deref(),
                raw_steer_service_tier,
            ) {
                Ok(patch) => patch,
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        } else {
            af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged
        };
        let data_dir = ctx.data_dir.to_path_buf();
        let sid_att = sid.clone();
        let (ingested_body, saved_attachments) = match tokio::task::spawn_blocking(move || {
            stage_session_uploads(&data_dir, &sid_att, &steer_body)
        })
        .await
        {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => return Some(ctx.err(err.status, err.code, &err.message)),
            Err(err) => {
                return Some(ctx.err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    &err.to_string(),
                ));
            }
        };
        let mut dispatch_env = match TurnDispatchEnv::with_scope(ctx, queue_recall_scope) {
            Ok(env) => env,
            Err(err) => return Some(super::queued_turns::mobile_verify_error_response(ctx, err)),
        };
        dispatch_env.provenance = rights;
        let (dispatched, claimed) = match dispatch_session_turn_action_locked_inner(
            &dispatch_env,
            sid.clone(),
            ("steer".to_string(), Some(mid.to_string())),
            ingested_body,
            (None, effort_patch, service_tier_patch),
            saved_attachments,
            (None, rights.attended, TurnOrigin::Owner),
            false,
        )
        .await
        {
            Ok(val) => val,
            Err(err) => return Some(session_turn_error_response(ctx, err, &b1)),
        };
        let (popped, messages) = claimed.unwrap_or_default();
        let is_duplicate = dispatched.get("duplicate").and_then(Value::as_bool) == Some(true);
        if is_duplicate
            && matches!(
                popped.as_ref().and_then(|m| m.state.as_deref()),
                Some(af_desk_db::HELD_STATE_HELD | "unsure")
            )
        {
            let sid_drain = sid.clone();
            let can_drain = run_db(ctx.db, move |db| {
                let session = db.get_session(&sid_drain)?;
                Ok(session.archived_at.is_none()
                    && !session.status.eq_ignore_ascii_case("archived")
                    && session.status != "stopped")
            })
            .await
            .unwrap_or(false);
            if can_drain {
                let has_active = ctx
                    .state
                    .session
                    .active_turns
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .contains_key(&sid);
                if !has_active {
                    drop(_guard);
                    crate::session_runner::drain_next_queued_turn(
                        ctx.db,
                        &ctx.state.session,
                        ctx.realtime,
                        ctx.data_dir,
                        &sid,
                    )
                    .await;
                }
            }
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "status": "steered",
                "sent": popped.as_ref().map(|m| crate::held_queue::shape_queued_message_json(m, is_owner)),
                "messages": crate::held_queue::shape_queued_messages_json(&messages, is_owner),
                "turn": dispatched,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if !msg_part.contains('/') {
        if (*method == Method::PATCH || *method == Method::DELETE)
            && let Some(turn_id) = af_desk_db::write_sessions::queued_owner_turn_id(msg_part)
        {
            return Some(super::queued_turns::change(ctx, sid, msg_part, turn_id, method).await);
        }
        let lock = ctx.state.session_lock(&sid);
        let _guard = lock.lock().await;
        if (*method == Method::PATCH || *method == Method::DELETE)
            && let Some(denied) = super::queued_turns::refuse_unless_owner_or_phone_queued_message(
                ctx,
                &sid,
                msg_part,
                *method == Method::PATCH,
            )
            .await
        {
            return Some(denied);
        }
        if (*method == Method::PATCH || *method == Method::DELETE)
            && let Some(denied) = super::queued_turns::refuse_unless_owner_or_phone(
                ctx, &sid, msg_part, method, false,
            )
            .await
        {
            return Some(denied);
        }
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        if let Some(denied) = super::queued_turns::in_flight(ctx, &sid, msg_part) {
            return Some(denied);
        }
        let mid_owned = msg_part.to_string();
        if *method == Method::PATCH {
            let sid_arch = sid.clone();
            if let Err(err) =
                run_db(ctx.db, move |db| db.ensure_session_not_archived(&sid_arch)).await
            {
                return Some(db_error_response(err, &b1));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(err) = af_desk_db::write_sessions::reject_reserved_client_message_id(&body) {
                return Some(db_error_response(err, &b1));
            }
            if let Err(err) =
                check_queued_team_command(&queue_session, &queue_session.provider, &body, "queue")
            {
                return Some(db_error_response(err, &b1));
            }
            let body_meta = body.clone();
            let mut raw_input = queued_input(body);
            if let Err(err) = lift_queue_metadata(&body_meta, &mut raw_input, false) {
                return Some(db_error_response(err, &b1));
            }
            if let Err(resp) = accept_session_material(ctx, &mut raw_input, &sid).await {
                return Some(*resp);
            }
            let data_dir = ctx.data_dir.to_path_buf();
            let sid_att = sid.clone();
            let ingest_res = tokio::task::spawn_blocking(move || {
                stage_session_uploads(&data_dir, &sid_att, &raw_input)
            })
            .await;
            let (input, saved_attachments) = match ingest_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => return Some(ctx.err(err.status, err.code, &err.message)),
                Err(err) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        &err.to_string(),
                    ));
                }
            };
            let data_dir_for_db = ctx.data_dir.to_path_buf();
            let actor_for_quotes = ctx.actor.to_string();
            let quote_scope = queue_recall_scope.clone();
            let edited_id = mid_owned.clone();
            let res = run_db(ctx.db, move |db| {
                let mut input_checked = input;
                let session = db.get_session(&sid)?;
                if team_command_text(&session.provider, &input_checked, "queue")?.is_some() {
                    let saved = db.peek_queued_message(&sid, &mid_owned)?;
                    let mut merged = input_checked.clone();
                    af_desk_db::write_sessions::retain_queued_files(&mut merged, &saved.input);
                    check_queued_team_command(&session, &session.provider, &merged, "queue")?;
                }
                if let Err(recall_err) =
                    crate::conversation_recall::validate_and_prepare_session_message_quotes_on_db(
                        db,
                        &data_dir_for_db,
                        &actor_for_quotes,
                        &quote_scope,
                        &sid,
                        &mut input_checked,
                    )
                {
                    return Ok(Err(recall_err));
                }
                let mut pending = saved_attachments;
                let _ = resolve_and_assign_body_attachments_on_db(
                    &mut input_checked,
                    &data_dir_for_db,
                    db,
                    pending.files_mut(),
                )
                .map_err(attachment_error_to_db_error)?;
                let prepared_artifacts = pending.prepare_artifact_registrations(&data_dir_for_db);
                let now_ms = chrono::Utc::now().timestamp_millis();
                let new_ids = pending.artifact_ids();
                let mut register_on_tx =
                    |tx: &af_desk_db::rusqlite::Connection| -> Result<(), DbError> {
                        if prepared_artifacts.is_empty() {
                            return Ok(());
                        }
                        let project_id: Option<String> = tx
                            .query_row(
                                "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                                [&sid],
                                |r| r.get(0),
                            )
                            .ok()
                            .flatten();
                        register_saved_attachments_as_artifacts_on_tx(
                            tx,
                            project_id.as_deref(),
                            Some(&sid),
                            None,
                            None,
                            &prepared_artifacts,
                            now_ms,
                        )
                    };
                let result = db.update_queued_message_with_publish_on_tx(
                    &sid,
                    &mid_owned,
                    &input_checked,
                    &new_ids,
                    is_owner,
                    af_desk_db::write_sessions::SessionQueueHooks {
                        on_tx: Some(&mut register_on_tx),
                        publish: Some(&mut || pending.publish()),
                    },
                )?;
                let _saved_attachments = pending.finish();
                Ok(Ok(result))
            })
            .await;
            if matches!(res, Ok(Ok(_))) {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok(Ok(messages)) => {
                    let Some(edited) = messages.iter().find(|message| message.id == edited_id)
                    else {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "internal_error",
                            "Edited message missing from queue",
                        ));
                    };
                    let mut response =
                        crate::held_queue::shape_queued_message_json(edited, is_owner);
                    response["from"] = json!(
                        edited
                            .sender
                            .as_deref()
                            .filter(|sender| matches!(
                                *sender,
                                "orchestrator" | "pm" | "factory" | "automation" | "codeden"
                            ))
                            .unwrap_or("user")
                    );
                    response["messages"] = json!(crate::held_queue::shape_queued_messages_json(
                        &messages, is_owner
                    ));
                    json_response_opts(StatusCode::OK, &response, ctx.csp_host, ctx.skip_csp)
                }
                Ok(Err(recall_err)) => recall_err.into_response(ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::DELETE {
            let sid_drain = sid.clone();
            let res = run_db(ctx.db, move |db| {
                let (popped, messages) = db.delete_or_send_queued_message_checked(
                    &sid_drain, &mid_owned, false, is_owner,
                )?;
                let removed_barrier = matches!(
                    popped.as_ref().and_then(|m| m.state.as_deref()),
                    Some(af_desk_db::HELD_STATE_HELD | "unsure")
                );
                let can_drain = if removed_barrier {
                    let session = db.get_session(&sid_drain)?;
                    session.archived_at.is_none()
                        && !session.status.eq_ignore_ascii_case("archived")
                        && session.status != "stopped"
                } else {
                    false
                };
                Ok((messages, can_drain))
            })
            .await;
            return Some(match res {
                Ok((messages, can_drain)) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    if can_drain {
                        let has_active = ctx
                            .state
                            .session
                            .active_turns
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .contains_key(&sid);
                        if !has_active {
                            drop(_guard);
                            crate::session_runner::drain_next_queued_turn(
                                ctx.db,
                                &ctx.state.session,
                                ctx.realtime,
                                ctx.data_dir,
                                &sid,
                            )
                            .await;
                        }
                    }
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "ok": true,
                            "messages": crate::held_queue::shape_queued_messages_json(&messages, is_owner),
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }
    None
}

async fn handle_orchestration(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let sub = path.strip_prefix("/orchestration").unwrap_or("");
    if matches!(
        (method, sub),
        (&Method::GET, "/orchestrator") | (&Method::POST, "/orchestrator")
    ) || (*method == Method::POST && sub == "/orchestrator/start-fresh")
    {
        let body = if *method == Method::POST {
            match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            }
        } else {
            json!({})
        };
        let force_new = sub == "/orchestrator/start-fresh";
        let data_dir = ctx.data_dir.to_path_buf();
        let is_post = *method == Method::POST;
        let orch_initiator = af_desk_db::UsageInitiatorKind::from_grant(
            crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
        );
        let start = move |db: &DeskDb, replacing: Option<&[String]>| {
            let (mut session, seq, archived_ids) = ensure_role_session_with_enabled_provider(
                db,
                &data_dir,
                "orchestrator",
                None,
                &body,
                RoleSessionStart {
                    replacing,
                    is_write_request: is_post,
                    initiator: orch_initiator,
                },
            )?;
            crate::policy_shadow::populate_session_effective_autonomy_on_db(
                db,
                &data_dir,
                &mut session,
            );
            Ok((session, seq, archived_ids))
        };
        let res = if force_new {
            if let Err(err) = run_db(ctx.db, |db| {
                db.ensure_role_sessions_archivable_no_held("orchestrator", None)
            })
            .await
            {
                return Some(db_error_response(err, &b1));
            }
            archived_turns::start_fresh_role_session(ctx, "orchestrator", None, start).await
        } else {
            run_db(ctx.db, move |db| start(db, None)).await
        };
        if let Ok((_, seq, _)) = &res
            && *seq > 0
        {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(match res {
            Ok((session, seq, archived_ids)) => {
                let session_value = serialize_session_with_host_login_async(ctx, &session).await;
                let mut payload = json!({ "session": session_value, "seq": seq });
                if let Some(archived_id) = archived_ids.into_iter().next() {
                    payload["archivedSessionId"] = Value::String(archived_id);
                }
                json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
            }
            Err(DbError::Conflict { code, .. })
                if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                crate::providers::agy_read_only_unavailable_response(
                    Some(ctx.data_dir),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }
    if *method == Method::POST && sub == "/orchestrator/messages" {
        let mut body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let material_target = MaterialSendTarget::SessionCreate {
            target_project_id: None,
        };
        if let Err(resp) = accept_material(ctx, &mut body, material_target).await {
            return Some(*resp);
        }
        return Some(
            wake_response(
                ctx,
                &b1,
                user_wake(RoleTarget::Orchestrator, body),
                &Registry::default(),
            )
            .await,
        );
    }
    if *method == Method::POST && sub == "/home/project-request" {
        return Some(handle_home_project_request(ctx, &b1).await);
    }
    if *method == Method::POST
        && let Some(binding_id) = sub
            .strip_prefix("/home/project-request/")
            .and_then(|rest| rest.strip_suffix("/confirm"))
            .filter(|id| !id.is_empty() && !id.contains('/'))
    {
        return Some(handle_home_project_confirm(ctx, &b1, binding_id.to_string()).await);
    }
    if let Some(rest) = sub.strip_prefix("/projects/")
        && let Some((pid, tail)) = rest.split_once('/')
    {
        let registry = match run_db(ctx.db, Registry::aliases).await {
            Ok(registry) => registry,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let mut project_id = pid.to_string();
        registry.storage_id(&mut project_id);
        if tail == "status" && *method == Method::GET {
            let data_dir_status = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                let mut project = db.get_project(&project_id)?;
                let mut sessions =
                    db.list_visible_sessions(Some(&project.id), None, None, false)?;
                crate::policy_shadow::populate_sessions_effective_autonomy_on_db(
                    db,
                    &data_dir_status,
                    &mut sessions,
                );
                registry.public_id(&mut project.id);
                for session in &mut sessions {
                    registry.session(session);
                }
                let mut sessions_val = serde_json::to_value(&sessions)?;
                crate::policy_shadow::enrich_sessions_host_login_in_use_on_db(
                    db,
                    sessions
                        .iter()
                        .map(|s| (s.id.as_str(), s.provider.as_str(), s.account_id.as_deref())),
                    &mut sessions_val,
                );
                db.enrich_sessions_array_pm_pending_wake(&mut sessions_val)?;
                Ok(json!({ "project": project, "sessions": sessions_val }))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if matches!(tail, "pm" | "pm/start-fresh") && matches!(*method, Method::GET | Method::POST)
        {
            let body = if *method == Method::POST {
                match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                }
            } else {
                json!({})
            };
            let force_new = tail == "pm/start-fresh";
            let mut stopped = Stopped::default();
            if force_new {
                let pid_held = project_id.clone();
                if let Err(err) = run_db(ctx.db, move |db| {
                    db.ensure_role_sessions_archivable_no_held("pm", Some(&pid_held))
                })
                .await
                {
                    return Some(db_error_response(err, &b1));
                }
                match super::work_tasks::stop_before_fresh_start(&project_id, ctx).await {
                    BeforeLeaving::GoOn => {}
                    BeforeLeaving::Stopped(confirmed) => stopped = confirmed,
                    BeforeLeaving::Refused(reply) => return Some(reply),
                }
            }
            let data_dir = ctx.data_dir.to_path_buf();
            let is_post = *method == Method::POST;
            let pm_initiator = af_desk_db::UsageInitiatorKind::from_grant(
                crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
            );
            let fresh_project_id = project_id.clone();
            let confirmed = stopped.clone();
            let start = move |db: &DeskDb, replacing: Option<&[String]>| {
                let _ = db.get_project(&project_id)?;
                confirmed.ensure_still_stopped(db)?;
                let (mut session, seq, archived_ids) = ensure_role_session_with_enabled_provider(
                    db,
                    &data_dir,
                    "pm",
                    Some(&project_id),
                    &body,
                    RoleSessionStart {
                        replacing,
                        is_write_request: is_post,
                        initiator: pm_initiator,
                    },
                )?;
                crate::policy_shadow::populate_session_effective_autonomy_on_db(
                    db,
                    &data_dir,
                    &mut session,
                );
                Ok((session, seq, archived_ids))
            };
            let res = if force_new {
                archived_turns::start_fresh_role_session(ctx, "pm", Some(fresh_project_id), start)
                    .await
            } else {
                run_db(ctx.db, move |db| start(db, None)).await
            };
            if let Ok((_, seq, _)) = &res
                && *seq > 0
            {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            return Some(match res {
                Ok((mut session, seq, archived_ids)) => {
                    registry.session(&mut session);
                    let session_value =
                        serialize_session_with_host_login_async(ctx, &session).await;
                    let mut payload = json!({ "session": session_value, "seq": seq });
                    if let Some(archived_id) = archived_ids.into_iter().next() {
                        payload["archivedSessionId"] = Value::String(archived_id);
                    }
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(DbError::Conflict { code, .. })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    crate::providers::agy_read_only_unavailable_response(
                        Some(ctx.data_dir),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err @ DbError::Conflict { code, .. }) if code == NOT_STOPPED_CODE => {
                    match super::work_tasks::refuse_if_open(ctx, &stopped).await {
                        Some(reply) => reply,
                        None => db_error_response(err, &b1),
                    }
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if tail == "pm/messages" && *method == Method::POST {
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let material_target = MaterialSendTarget::HomeProjectRequest {
                target_project_id: Some(&project_id),
                project_name: None,
            };
            if let Err(resp) = accept_material(ctx, &mut body, material_target).await {
                return Some(*resp);
            }
            return Some(
                wake_response(
                    ctx,
                    &b1,
                    user_wake(RoleTarget::Pm(project_id), body),
                    &registry,
                )
                .await,
            );
        }
    }
    if sub == "/overview" && *method == Method::GET {
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let actor = ctx.actor.to_owned();
        let res = run_db(ctx.db, move |db| {
            let (orch, mut pms) = db.role_session_refs()?;
            let registry = Registry::aliases(db)?;
            registry.public_keys(&mut pms);
            let mut notices =
                db.list_notices(None, scope.allowed_ids(None, &registry).as_deref())?;
            let mut conflicts = if conflicts::owner(&actor).is_ok() {
                db.list_session_conflicts(None, &actor, "open")?
            } else {
                Vec::new()
            };
            registry.public_rows(&mut notices);
            for row in &mut conflicts {
                conflicts::public_record(&registry, row);
            }
            if scope.is_restricted() {
                pms.retain(|pid, _| scope.allows(Some(pid), &registry));
            }
            Ok(json!({
                "orchestrator": orch,
                "pms": pms,
                "notices": notices,
                "conflicts": conflicts
            }))
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if sub == "/roles" && *method == Method::GET {
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let (orch, mut pms) = db.role_session_refs()?;
            let registry = Registry::aliases(db)?;
            registry.public_keys(&mut pms);
            if scope.is_restricted() {
                pms.retain(|pid, _| scope.allows(Some(pid), &registry));
            }
            Ok(json!({ "orchestrator": orch, "pms": pms }))
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if sub == "/notices" && *method == Method::GET {
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let q = parse_query_map(ctx.raw_query);
        let pid = q.get("projectId").cloned();
        let res = run_db(ctx.db, move |db| {
            let registry = Registry::aliases(db)?;
            let db_pid = pid.clone().map(|mut id| {
                registry.storage_id(&mut id);
                id
            });
            let mut notices = db.list_notices(
                db_pid.as_deref(),
                scope.allowed_ids(None, &registry).as_deref(),
            )?;
            registry.public_rows(&mut notices);
            Ok(notices)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(
                StatusCode::OK,
                &json!({ "notices": v }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }
    None
}

async fn handle_conflicts(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if *method != Method::GET {
        return None;
    }
    if let Err(err) = conflicts::owner(ctx.actor) {
        return Some(db_error_response(err, &b1));
    }
    let actor = ctx.actor.to_owned();
    let id = path.strip_prefix("/conflicts/").map(str::to_owned);
    let q = parse_query_map(ctx.raw_query);
    let mut project = q.get("projectId").cloned();
    let status = q.get("status").cloned().unwrap_or_else(|| "open".into());
    let result = run_db(ctx.db, move |db| {
        let registry = Registry::aliases(db)?;
        if let Some(id) = id {
            let mut record = db.session_conflict(&id, &actor)?;
            conflicts::public_record(&registry, &mut record);
            return Ok(record);
        }
        if let Some(pid) = &mut project {
            registry.storage_id(pid);
        }
        let mut list = db.list_session_conflicts(project.as_deref(), &actor, &status)?;
        for row in &mut list {
            conflicts::public_record(&registry, row);
        }
        Ok(json!({ "conflicts": list }))
    })
    .await;
    Some(match result {
        Ok(value) => json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    use serde_json::json;

    use super::{
        EnvRoleWakePort, RoleTarget, RoleWakePort, TurnOrigin, WakeOrigin, WakeProvenance,
        WorktreeIdentity, WorktreeRemovalOutcome, WorktreeRetirement, wake_turn_origin,
    };
    use crate::orchestration::role_wake::authorize_role_wake;

    async fn remove_session_worktree_safely(
        approved_repo_root: Option<&Path>,
        worktree_path: &Path,
    ) -> WorktreeRemovalOutcome {
        WorktreeRetirement {
            approved_repo_root: approved_repo_root.map(Path::to_path_buf),
            probe: WorktreeIdentity::capture(worktree_path),
            lsp_manager: None,
        }
        .run()
        .await
    }

    fn run_git_sync(dir: &Path, args: &[&str]) {
        let out = crate::git_env::git_std_command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_temp_git_repo(root: &Path, name: &str) -> PathBuf {
        let repo = root.join(name);
        fs::create_dir_all(&repo).expect("create repo dir");
        run_git_sync(&repo, &["init"]);
        fs::write(repo.join("README.md"), "initial\n").expect("write readme");
        run_git_sync(&repo, &["add", "README.md"]);
        run_git_sync(&repo, &["commit", "-m", "init"]);
        repo
    }

    #[test]
    fn swarm_batch_decision_auth_and_host_mode_matrix() {
        use crate::config::HostMode;
        use http::StatusCode;

        for owner in [
            "desktop_owner:local",
            "ssh_attach:session-1",
            "mobile:standard",
        ] {
            assert_eq!(
                super::swarm_batch_decision_denial(owner, HostMode::Normal, "owner only", true),
                None
            );
            assert_eq!(
                super::swarm_batch_decision_denial(owner, HostMode::Normal, "owner only", false),
                None
            );
            assert_eq!(
                super::swarm_batch_decision_denial(owner, HostMode::BootHold, "owner only", false),
                None
            );
            assert_eq!(
                super::swarm_batch_decision_denial(owner, HostMode::BootHold, "owner only", true)
                    .map(|(status, code, _)| (status, code)),
                Some((StatusCode::CONFLICT, "host_boot_hold"))
            );
            for mode in [HostMode::Quarantine, HostMode::Adopting] {
                for require_normal in [true, false] {
                    assert_eq!(
                        super::swarm_batch_decision_denial(
                            owner,
                            mode,
                            "owner only",
                            require_normal
                        )
                        .map(|(status, code, _)| (status, code)),
                        Some((StatusCode::CONFLICT, "host_boot_hold"))
                    );
                }
            }
        }
        for actor in [
            "session:abc",
            "pm:proj-1",
            "bot:bot-1",
            "mobile:device-1",
            "mobile:readonly",
            "qa:node",
            "anonymous",
            "system:role_wake",
            "",
        ] {
            for mode in [HostMode::Normal, HostMode::BootHold] {
                assert_eq!(
                    super::swarm_batch_decision_denial(actor, mode, "owner only", true)
                        .map(|(status, code, _)| (status, code)),
                    Some((StatusCode::FORBIDDEN, "owner_required"))
                );
            }
        }
    }

    #[tokio::test]
    async fn worktree_removal_protects_dirty_untracked_and_external_repos_and_removes_clean() {
        let root = std::env::temp_dir().join(format!("af-wt-safe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        let approved = init_temp_git_repo(&root, "approved-repo");
        let external = init_temp_git_repo(&root, "external-repo");

        let wt_dirty = root.join("wt-dirty");
        run_git_sync(
            &approved,
            &[
                "worktree",
                "add",
                "-b",
                "branch-dirty",
                wt_dirty.to_str().unwrap(),
            ],
        );
        fs::write(wt_dirty.join("README.md"), "modified uncommitted\n").expect("modify tracked");
        let dirty_outcome = remove_session_worktree_safely(Some(&approved), &wt_dirty).await;
        assert_eq!(dirty_outcome.status, "kept_changes");
        assert!(wt_dirty.exists());
        assert_eq!(
            fs::read_to_string(wt_dirty.join("README.md")).expect("read kept tracked"),
            "modified uncommitted\n"
        );

        let wt_untracked = root.join("wt-untracked");
        run_git_sync(
            &approved,
            &[
                "worktree",
                "add",
                "-b",
                "branch-untracked",
                wt_untracked.to_str().unwrap(),
            ],
        );
        fs::write(wt_untracked.join("unsaved.txt"), "important draft\n").expect("write untracked");
        let untracked_outcome =
            remove_session_worktree_safely(Some(&approved), &wt_untracked).await;
        assert_eq!(untracked_outcome.status, "kept_changes");
        assert!(wt_untracked.join("unsaved.txt").exists());

        let wt_external = root.join("wt-external");
        run_git_sync(
            &external,
            &[
                "worktree",
                "add",
                "-b",
                "branch-ext",
                wt_external.to_str().unwrap(),
            ],
        );
        let ext_outcome = remove_session_worktree_safely(Some(&approved), &wt_external).await;
        assert_eq!(ext_outcome.status, "skipped_external");
        assert!(wt_external.exists());

        let main_outcome = remove_session_worktree_safely(Some(&approved), &approved).await;
        assert_eq!(main_outcome.status, "skipped_external");
        assert!(approved.exists());

        let no_repo_outcome = remove_session_worktree_safely(None, &wt_external).await;
        assert_eq!(no_repo_outcome.status, "skipped_external");
        assert!(wt_external.exists());

        let standalone_outcome = remove_session_worktree_safely(Some(&approved), &external).await;
        assert_eq!(standalone_outcome.status, "skipped_external");
        assert!(external.exists());

        let wt_staged = root.join("wt-staged");
        run_git_sync(
            &approved,
            &[
                "worktree",
                "add",
                "-b",
                "branch-staged",
                wt_staged.to_str().unwrap(),
            ],
        );
        fs::write(wt_staged.join("staged.txt"), "staged work\n").expect("write staged");
        run_git_sync(&wt_staged, &["add", "staged.txt"]);
        let staged_outcome = remove_session_worktree_safely(Some(&approved), &wt_staged).await;
        assert_eq!(staged_outcome.status, "kept_changes");
        assert!(wt_staged.join("staged.txt").exists());

        let wt_clean = root.join("wt-clean");
        run_git_sync(
            &approved,
            &[
                "worktree",
                "add",
                "-b",
                "branch-clean",
                wt_clean.to_str().unwrap(),
            ],
        );
        let clean_outcome = remove_session_worktree_safely(Some(&approved), &wt_clean).await;
        assert_eq!(clean_outcome.status, "removed");
        assert!(!wt_clean.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn derived_session_routes_fail_closed_with_501_without_mutating_parent_turns() {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;

        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let running = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "active" }),
                TurnOrigin::Host,
            )
            .expect("append running turn");
        let running_id = running["turnId"].as_str().expect("running turnId");
        let queued = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "queued" }),
                TurnOrigin::Host,
            )
            .expect("append queued turn");
        let queued_id = queued["turnId"].as_str().expect("queued turnId");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();

        let expected_capabilities: [(&str, &str); 0] = [];
        let payload = serde_json::to_vec(&json!({ "text": "read-only question" })).expect("json");
        let probe = crate::capability::ProbeCtx::default();
        for action in ["side-chat", "review", "handoff", "promote"] {
            let api_path = format!("/api/sessions/{}/{action}", session.id);
            assert!(
                crate::capability::gate(&Method::POST, &api_path, &probe, None, true).is_none(),
                "built action={action} must pass capability gate"
            );
        }
        for (action, expected_capability) in expected_capabilities {
            let api_path = format!("/api/sessions/{}/{action}", session.id);
            let gate_resp = crate::capability::gate(&Method::POST, &api_path, &probe, None, true)
                .expect("capability gate matched");
            assert_eq!(
                gate_resp.status(),
                StatusCode::NOT_IMPLEMENTED,
                "action={action}"
            );
            let bytes = gate_resp
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes();
            let parsed: Value = serde_json::from_slice(&bytes).expect("json body");
            assert_eq!(
                parsed["error"]["code"], "capability_unavailable",
                "action={action}"
            );
            assert_eq!(
                parsed["error"]["capability"], expected_capability,
                "action={action}"
            );
            assert_eq!(parsed["error"]["reason"], "not_built", "action={action}");

            let ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &data_dir,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: "owner",
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: None,
                raw_query: None,
                body: &payload,
            };
            let path = format!("/sessions/{}/{action}", session.id);
            assert!(
                super::handle(&Method::POST, &path, &ctx).await.is_none(),
                "dead stub arm for {action} must be removed"
            );
        }

        assert!(
            b3.session
                .active_turns
                .lock()
                .expect("active_turns")
                .is_empty(),
            "fail-closed route must not spawn a parent turn"
        );
        assert_eq!(
            db.get_session(&session.id).expect("session").status,
            "running"
        );
        let turns = db.list_turns(&session.id).expect("turns");
        assert_eq!(turns.len(), 2);
        assert_eq!(
            turns
                .iter()
                .find(|t| t.id == running_id)
                .map(|t| t.status.as_str()),
            Some("running")
        );
        assert_eq!(
            turns
                .iter()
                .find(|t| t.id == queued_id)
                .map(|t| t.status.as_str()),
            Some("queued")
        );
        assert_eq!(db.list_items(&session.id).expect("items").len(), 2);

        let no_cli = std::env::temp_dir().join(format!("af-compact-no-cli-{}", session.id));
        *b3.env.test_provider_exec_env.lock().expect("exec env") =
            Some(crate::providers::drivers::TestProviderExecEnv {
                bin_dir: no_cli.clone(),
                home_dir: no_cli,
                child_env: std::collections::BTreeMap::new(),
                stripped_env_prefixes: Vec::new(),
            });
        let empty_body = b"{}";
        let compact_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "owner",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: empty_body,
        };
        let compact_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", session.id),
            &compact_ctx,
        )
        .await
        .expect("compact route matched");
        assert_eq!(compact_resp.status(), StatusCode::OK);
        let turns_after_compact = db.list_turns(&session.id).expect("turns after compact");
        assert!(
            turns_after_compact.iter().all(|t| {
                (t.id == running_id && t.status == "interrupted" && t.completed_at.is_some())
                    || (t.id == queued_id && t.status != "interrupted")
            }),
            "compact must interrupt only the running turn, got: {turns_after_compact:?}"
        );

        let (mut idle_session, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "pm", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create idle session");
        idle_session.resume_token = Some("claude-compact-tok-1".to_string());
        let first_turn = crate::session_runner::prepare_session_turn_context(
            &db,
            &data_dir,
            &idle_session,
            &idle_session.cwd,
            "Turn 1 before idle compact",
        )
        .await;
        first_turn.commit_turn_context_delivered(idle_session.resume_token.as_deref());
        let second_before_compact = crate::session_runner::prepare_session_turn_context(
            &db,
            &data_dir,
            &idle_session,
            &idle_session.cwd,
            "Turn 2 before idle compact",
        )
        .await;
        assert!(
            second_before_compact
                .effective_prompt
                .starts_with("[Turn Context]\nCurrent UTC date:"),
            "{}",
            second_before_compact.effective_prompt
        );

        let idle_compact_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "owner",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: empty_body,
        };
        let idle_compact_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", idle_session.id),
            &idle_compact_ctx,
        )
        .await
        .expect("idle compact route matched");
        assert_eq!(idle_compact_resp.status(), StatusCode::OK);

        let after_idle_compact = crate::session_runner::prepare_session_turn_context(
            &db,
            &data_dir,
            &idle_session,
            &idle_session.cwd,
            "Turn 3 after idle compact",
        )
        .await;
        assert!(
            after_idle_compact
                .effective_prompt
                .starts_with("[Turn Context]\nCurrent UTC date:"),
            "{}",
            after_idle_compact.effective_prompt
        );
    }

    #[tokio::test]
    async fn side_chat_route_creates_readonly_child_without_mutating_parent_turns() {
        use std::sync::Arc;

        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;

        let db = Arc::new(af_desk_db::test_support::open_existing_install_in_memory());
        let (parent, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create parent session");
        let _ = db
            .append_session_turn_message(
                &parent.id,
                "messages",
                &json!({ "text": "active" }),
                TurnOrigin::Host,
            )
            .expect("append running turn");
        let _ = db
            .append_session_turn_message(
                &parent.id,
                "messages",
                &json!({ "text": "queued" }),
                TurnOrigin::Host,
            )
            .expect("append queued turn");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();

        let make_ctx = |body: &'static [u8]| Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "owner",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body,
        };

        let probe = crate::capability::ProbeCtx::default();
        let gate_path = format!("/api/sessions/{}/side-chat", parent.id);
        assert!(
            crate::capability::gate(&Method::POST, &gate_path, &probe, None, true).is_none(),
            "sessions.side_chat capability must allow POST /side-chat"
        );

        let valid_body: &'static [u8] = br#"{"question":"why is test X failing?"}"#;
        let resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &make_ctx(valid_body),
        )
        .await
        .expect("side-chat route matched");
        assert_eq!(resp.status(), StatusCode::CREATED);
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).expect("json");
        let child_id = parsed["sessionId"].as_str().expect("sessionId").to_string();
        assert_eq!(parsed["session"]["autonomy"], "read_only");
        assert!(parsed["session"]["worktreePath"].is_null());
        assert_eq!(parsed["session"]["forkedFrom"]["sessionId"], parent.id);
        assert_eq!(parsed["session"]["forkedFrom"]["kind"], "side_chat");

        assert_eq!(db.list_turns(&parent.id).expect("parent turns").len(), 2);
        assert_eq!(db.list_items(&parent.id).expect("parent items").len(), 2);
        assert_eq!(db.list_turns(&child_id).expect("child turns").len(), 1);
        assert_eq!(db.list_items(&child_id).expect("child items").len(), 1);

        let nested_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{child_id}/side-chat"),
            &make_ctx(valid_body),
        )
        .await
        .expect("nested side-chat route matched");
        assert_eq!(nested_resp.status(), StatusCode::CONFLICT);
        let nested_bytes = nested_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let nested_json: Value = serde_json::from_slice(&nested_bytes).expect("json");
        assert_eq!(nested_json["error"]["code"], "side_chat_nested");

        let (agy_parent, _) = db
            .create_session(
                &json!({ "provider": "agy", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create agy session");
        let agy_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", agy_parent.id),
            &make_ctx(valid_body),
        )
        .await
        .expect("agy side-chat route matched");
        assert_eq!(agy_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

        let bad_type_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &make_ctx(br#"{"question":123}"#),
        )
        .await
        .expect("invalid question type side-chat route matched");
        assert_eq!(bad_type_resp.status(), StatusCode::BAD_REQUEST);

        let (other_parent, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create other session");
        let other_turn = db
            .append_session_turn_message(
                &other_parent.id,
                "messages",
                &json!({ "text": "other session secret" }),
                TurnOrigin::Host,
            )
            .expect("append other turn");
        let other_turn_id = other_turn["turnId"]
            .as_str()
            .expect("other turn id")
            .to_string();
        let parent_turn_id = db.list_turns(&parent.id).expect("parent turns")[0]
            .id
            .clone();
        let before_count = db
            .list_visible_sessions(None, None, None, true)
            .expect("list")
            .len();

        for bad_tid in ["nonexistent-turn-id", other_turn_id.as_str()] {
            let bad_vec = serde_json::to_vec(&json!({
                "question": "should fail closed",
                "turnId": bad_tid,
            }))
            .expect("bad turn body");
            let bad_ctx = Batch3Context {
                body: &bad_vec,
                ..make_ctx(valid_body)
            };
            let bad_resp = super::handle(
                &Method::POST,
                &format!("/sessions/{}/side-chat", parent.id),
                &bad_ctx,
            )
            .await
            .expect("bad turnId side-chat route matched");
            assert_eq!(bad_resp.status(), StatusCode::NOT_FOUND, "{bad_tid}");
            let bad_bytes = bad_resp
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes();
            let bad_json: Value = serde_json::from_slice(&bad_bytes).expect("json");
            assert_eq!(bad_json["error"]["code"], "turn_not_found", "{bad_tid}");
        }
        assert_eq!(
            db.list_visible_sessions(None, None, None, true)
                .expect("list after")
                .len(),
            before_count
        );

        let valid_tid_vec = serde_json::to_vec(&json!({
            "question": "anchored question",
            "turnId": parent_turn_id,
        }))
        .expect("valid turn body");
        let valid_tid_ctx = Batch3Context {
            body: &valid_tid_vec,
            ..make_ctx(valid_body)
        };
        let valid_tid_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &valid_tid_ctx,
        )
        .await
        .expect("valid turnId side-chat route matched");
        assert_eq!(valid_tid_resp.status(), StatusCode::CREATED);
        let valid_tid_bytes = valid_tid_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let valid_tid_json: Value = serde_json::from_slice(&valid_tid_bytes).expect("json");
        assert_eq!(
            valid_tid_json["session"]["forkedFrom"]["turnId"],
            parent_turn_id
        );

        let oversized_vec =
            serde_json::to_vec(&json!({ "question": "x".repeat(16_385) })).expect("oversized body");
        let oversized_ctx = Batch3Context {
            body: &oversized_vec,
            ..make_ctx(b"{}")
        };
        let oversized_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &oversized_ctx,
        )
        .await
        .expect("oversized side-chat route matched");
        assert_eq!(oversized_resp.status(), StatusCode::BAD_REQUEST);

        let _ = db
            .set_session_archived(&parent.id, true)
            .expect("archive parent");
        let archived_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &make_ctx(valid_body),
        )
        .await
        .expect("archived side-chat route matched");
        assert_eq!(archived_resp.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn only_direct_user_dispatch_mints_a_user_grant() {
        let db = super::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("db");
        let dir = std::env::temp_dir().join(format!("af-ungranted-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("dir");
        let (project, _) = db
            .create_project(
                &serde_json::json!({ "name": "ungranted", "path": dir.to_string_lossy() }),
            )
            .expect("project");

        let (guard, minted) = super::ungranted_role_turn(
            &db,
            crate::config::HostMode::Normal,
            "pm",
            Some(&project.id),
            true,
        )
        .expect("direct user");
        let minted = minted.expect("direct user input mints a grant");
        assert_eq!(minted.provenance(), super::WakeProvenance::User);
        assert!(minted.may_start_sessions());
        assert!(guard.is_some());

        let (guard, none) = super::ungranted_role_turn(
            &db,
            crate::config::HostMode::Normal,
            "pm",
            Some(&project.id),
            false,
        )
        .expect("internal turn");
        assert!(none.is_none(), "internal turns must not mint a grant");
        assert!(guard.is_some());

        let (_, worker) = super::ungranted_role_turn(
            &db,
            crate::config::HostMode::Normal,
            "agent",
            Some(&project.id),
            true,
        )
        .expect("worker");
        assert!(worker.is_none());
    }

    #[test]
    fn only_user_provenance_wakes_are_owner_input() {
        assert_eq!(wake_turn_origin(WakeProvenance::User), TurnOrigin::Owner);
        assert_eq!(
            wake_turn_origin(WakeProvenance::TransitionNotice),
            TurnOrigin::Host
        );
        assert_eq!(wake_turn_origin(WakeProvenance::Relay), TurnOrigin::Host);
    }

    #[tokio::test]
    async fn env_role_wake_port_never_marks_fleet_wakes_as_owner_input() {
        let dir = std::env::temp_dir().join(format!("af-dc4-env-wake-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("dir");
        let cli = dir.join("noop-cli.sh");
        fs::write(&cli, "#!/bin/sh\nexit 0\n").expect("cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod");
        let db = Arc::new(af_desk_db::test_support::open_existing_install_in_memory());
        let (project, _) = db
            .create_project(&json!({ "name": "env-wake", "path": dir.to_string_lossy() }))
            .expect("project");
        db.ensure_role_session_with_archived(
            "pm",
            Some(&project.id),
            false,
            &json!({}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("pm session");
        let sid = db
            .active_role_session_id("pm", Some(&project.id))
            .expect("lookup")
            .expect("pm session id");
        let state = Arc::new(crate::routes_batch3::Batch3State::default());
        *state.env.test_provider_bin.lock().expect("lock") = Some(cli);
        let port = EnvRoleWakePort {
            db: Arc::clone(&db),
            state: Arc::clone(&state.session),
            realtime: Arc::new(crate::event_hub::Batch4State::default()),
            data_dir: dir.clone(),
        };
        for (provenance, text) in [
            (WakeProvenance::TransitionNotice, "[Worker transition] r-1"),
            (WakeProvenance::User, "user provenance through the env port"),
        ] {
            let grant = authorize_role_wake(
                &db,
                RoleTarget::Pm(project.id.clone()),
                provenance,
                WakeOrigin::Direct,
            )
            .expect("grant");
            port.deliver_wake(sid.clone(), &grant, json!({ "input": { "text": text } }))
                .await
                .expect("deliver");
        }
        let items = db.list_items(&sid).expect("items");
        let user_items: Vec<_> = items
            .iter()
            .filter(|it| it.item["kind"] == "user_message")
            .collect();
        assert_eq!(user_items.len(), 2);
        assert!(
            user_items
                .iter()
                .all(|it| it.item["input"].get("origin").is_none()),
            "fleet wakes are host input"
        );
        assert!(db.session_owner_messages(&sid).expect("corpus").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    fn seed_decision_card_session(db: &Arc<af_desk_db::DeskDb>, cwd: &Path) -> String {
        let (session, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": cwd.to_string_lossy() }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let turn = db
            .append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": "propose" }),
                TurnOrigin::Host,
            )
            .expect("turn");
        let block = json!({
            "kind": "choice_list",
            "options": [{ "id": "a", "title": "Alpha" }, { "id": "b", "title": "Beta" }]
        });
        let done = db
            .complete_session_turn_with_params(
                af_desk_db::write_sessions::CompleteSessionTurnParams {
                    session_id: &session.id,
                    thread_id: turn["threadId"].as_str().expect("thread"),
                    turn_id: turn["turnId"].as_str().expect("turn id"),
                    assistant_text: "pick one",
                    resume_token: None,
                    file_evidence: None,
                    genui_blocks: vec![json!({ "fenceIndex": 0, "blockId": "x", "block": block })],
                    expected_provider: None,
                    expected_account_id: None,
                },
            )
            .expect("complete");
        let item_id = done["itemId"].as_str().expect("item id");
        let metrics = crate::decision_metrics::CardMetrics::from_block(
            &block,
            &Default::default(),
            &Default::default(),
        )
        .expect("metrics");
        assert!(crate::decision_metrics::record_card_created(
            db,
            true,
            crate::decision_metrics::SURFACE_SESSION,
            &session.id,
            &format!("{item_id}:0"),
            metrics,
        ));
        session.id
    }

    fn selected_cards(db: &Arc<af_desk_db::DeskDb>) -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM decision_card_metrics WHERE selected_at IS NOT NULL",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count")
    }

    #[tokio::test]
    async fn t_met_select_only_owner_input_counts_as_a_selection() {
        struct TmpDir(PathBuf);
        impl Drop for TmpDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("af-dc4-met-origin-{}", std::process::id()));
        let _guard = TmpDir(dir.clone());
        fs::create_dir_all(&dir).expect("dir");
        let cli = dir.join("noop-cli.sh");
        fs::write(&cli, "#!/bin/sh\nexit 0\n").expect("cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod");
        let db = Arc::new(af_desk_db::test_support::open_existing_install_in_memory());
        let state = Arc::new(crate::routes_batch3::Batch3State::default());
        *state.env.test_provider_bin.lock().expect("lock") = Some(cli);
        let realtime = Arc::new(crate::event_hub::Batch4State::default());

        let host_sid = seed_decision_card_session(&db, &dir);
        super::deliver_user_message_to_session(
            &db,
            &state.session,
            &realtime,
            &dir,
            &host_sid,
            "Alpha",
        )
        .await
        .expect("host delivery");
        assert_eq!(selected_cards(&db), 0, "host text is not a selection");

        let owner_sid = seed_decision_card_session(&db, &dir);
        let env = super::TurnDispatchEnv {
            db: &db,
            state: &state.session,
            realtime: &realtime,
            data_dir: &dir,
            actor: "owner",
            provenance: crate::policy_shadow::TurnProvenance::for_actor("owner"),
            recall_scope: crate::approved_recall::RecallProjectScope::Unrestricted,
            sender_device: None,
            side_chat_delivery: None,
            stop_request: std::sync::Mutex::new(super::StopRequest::NotAsked),
        };
        super::dispatch_session_turn_action_locked(
            &env,
            owner_sid.clone(),
            "messages".to_string(),
            json!({ "input": { "text": "Beta" } }),
            (
                None,
                af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
            ),
            super::PendingUploads::default(),
            (None, false, TurnOrigin::Owner),
        )
        .await
        .expect("owner dispatch");
        assert_eq!(selected_cards(&db), 1, "owner text selects");
    }

    #[tokio::test]
    async fn mobile_token_revalidation_failure_terminates_messages_and_send_now_with_401_before_db_access()
     {
        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::Value;

        let dir = std::env::temp_dir().join(format!(
            "af-b2-r6-reval-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = Arc::new(
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("db"),
        );
        let (project, _) = db
            .create_project(&json!({
                "name": "B2 R6 Reval",
                "slug": "b2-r6-reval",
                "path": dir.display().to_string()
            }))
            .expect("project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let sessions_before = db
            .list_sessions(None, None, None, true)
            .expect("sessions")
            .len();
        let turns_before = db.list_turns(&session.id).expect("turns").len();

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;

        let msg_body = serde_json::to_vec(&json!({
            "input": { "text": "must return 401 before session lookup or material verify" },
            "materialRefs": [{ "materialId": "mat-nonexistent" }]
        }))
        .expect("msg body");
        let create_body = serde_json::to_vec(&json!({
            "projectId": project.id,
            "role": "agent",
            "provider": "claude",
            "cwd": dir.display().to_string(),
            "input": { "text": "must return 401" }
        }))
        .expect("create body");

        let existing_msg_path = format!("/sessions/{}/messages", session.id);
        let switch_path = format!("/sessions/{}/switch-account", session.id);
        let post = async |path: &str, payload: &[u8], bearer: Option<&str>| {
            let ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &db,
                b2: &b2,
                state: &b3,
                realtime: &b4,
                data_dir: &dir,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: "mobile:standard",
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: bearer,
                raw_query: None,
                body: payload,
            };
            let resp = super::handle(&Method::POST, path, &ctx)
                .await
                .expect("handled");
            let status = resp.status();
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let parsed: Value = serde_json::from_slice(&bytes).expect("json");
            (status, parsed)
        };
        let issued =
            b2.issue_pair_code("localhost".into(), "test".into(), "mobile:standard".into());
        let phone = b2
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
        let (status, parsed) = post(&switch_path, &[], Some(&phone.session_token)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{parsed}");
        assert_eq!(parsed["error"]["code"], "account_auto_switch_forbidden");
        assert!(b2.revoke_device(&phone.session_id));

        for bearer in [
            None,
            Some("cds_revoked_r6_token"),
            Some(phone.session_token.as_str()),
        ] {
            let routes: [(&str, &[u8]); 5] = [
                ("/sessions", &create_body),
                ("/sessions/nonexistent-session-id/messages", &msg_body),
                (
                    "/sessions/nonexistent-session-id/queue/nonexistent-msg/send-now",
                    &[],
                ),
                (existing_msg_path.as_str(), &msg_body),
                (switch_path.as_str(), &[]),
            ];
            for (path, payload) in routes {
                let (status, parsed) = post(path, payload, bearer).await;
                assert_eq!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "path={path} bearer={bearer:?} body={parsed}"
                );
                assert_eq!(
                    parsed["error"]["code"], "unauthorized",
                    "path={path} body={parsed}"
                );
            }
        }

        assert_eq!(
            db.list_sessions(None, None, None, true)
                .expect("sessions")
                .len(),
            sessions_before
        );
        assert_eq!(
            db.list_turns(&session.id).expect("turns").len(),
            turns_before
        );
        assert!(db.list_recall_audit(50).expect("audit").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_multi_account_guard_fails_closed_for_unknown_and_unverified_providers() {
        for provider in crate::providers::SupportedProvider::ALL {
            let expected = provider
                .account_capabilities()
                .supports_concurrent_multi_account();
            let actual = crate::providers::account_capabilities_for_provider_id(provider.id())
                .supports_concurrent_multi_account();
            assert_eq!(actual, expected, "provider={}", provider.id());
        }
        assert!(
            !crate::providers::account_capabilities_for_provider_id("unknown-future-provider")
                .supports_concurrent_multi_account()
        );
        assert!(
            !crate::providers::account_capabilities_for_provider_id("ollama")
                .supports_concurrent_multi_account()
        );
        assert!(
            !crate::providers::account_capabilities_for_provider_id("")
                .supports_concurrent_multi_account()
        );
    }

    #[tokio::test]
    async fn compact_route_is_idempotent_without_double_counting_or_cancelling_drained_turn() {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;
        use crate::runtime_state::ActiveTurnHandle;

        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let data_dir =
            std::env::temp_dir().join(format!("af-compact-idem-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&data_dir).expect("mkdir data_dir");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let empty_body: &'static [u8] = b"{}";

        let make_ctx = || Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "owner",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: empty_body,
        };
        let manual_count = |sid: &str| -> u64 {
            let raw: Option<String> = db
                .with_conn(|conn| {
                    Ok(conn
                        .query_row(
                            "SELECT value FROM desk_flags WHERE key = ?1",
                            [format!("session_compact_counts:{sid}")],
                            |r| r.get(0),
                        )
                        .ok())
                })
                .expect("read compact counts");
            raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["manualCompactCount"].as_u64())
                .unwrap_or(0)
        };

        let (idle_s, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create idle session");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET resume_token = 'tok-idle-1' WHERE id = ?1",
                [idle_s.id.as_str()],
            )?;
            Ok(())
        })
        .expect("set resume token");

        for _ in 0..2 {
            let resp = super::handle(
                &Method::POST,
                &format!("/sessions/{}/compact", idle_s.id),
                &make_ctx(),
            )
            .await
            .expect("idle compact route");
            assert_eq!(resp.status(), StatusCode::OK);
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let body: Value = serde_json::from_slice(&bytes).expect("json");
            assert_eq!(body["status"], "idle");
            assert!(body.get("duplicate").is_none());
        }
        assert_eq!(manual_count(&idle_s.id), 1);

        let (run_s, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create running session");
        let _ = db
            .append_session_turn_message(
                &run_s.id,
                "messages",
                &json!({ "text": "turn 1" }),
                TurnOrigin::Host,
            )
            .expect("turn 1");
        let q = db
            .append_session_turn_message(
                &run_s.id,
                "messages",
                &json!({ "text": "turn 2" }),
                TurnOrigin::Host,
            )
            .expect("turn 2");
        let queued_id = q["turnId"].as_str().expect("queued turnId").to_string();

        let first = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", run_s.id),
            &make_ctx(),
        )
        .await
        .expect("first compact");
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(manual_count(&run_s.id), 1);

        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel();
        let (_done_tx, done_rx) = tokio::sync::oneshot::channel();
        b3.session
            .active_turns
            .lock()
            .expect("active_turns")
            .insert(
                run_s.id.clone(),
                ActiveTurnHandle {
                    turn_id: queued_id.clone(),
                    cancel_tx,
                    done_rx: Some(done_rx),
                    cli_settled_rx: None,
                    af_bound: false,
                },
            );
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'running' WHERE session_id = ?1 AND id = ?2",
                [run_s.id.as_str(), queued_id.as_str()],
            )?;
            tx.execute(
                "UPDATE sessions SET status = 'running' WHERE id = ?1",
                [run_s.id.as_str()],
            )?;
            Ok(())
        })
        .expect("mark drained turn running");

        let second = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", run_s.id),
            &make_ctx(),
        )
        .await
        .expect("second compact");
        assert_eq!(second.status(), StatusCode::OK);
        let second_bytes = second.into_body().collect().await.expect("body").to_bytes();
        let second_body: Value = serde_json::from_slice(&second_bytes).expect("json");
        assert_eq!(second_body["status"], "queued");
        assert!(second_body.get("duplicate").is_none());
        assert!(matches!(
            cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(
            b3.session
                .active_turns
                .lock()
                .expect("active_turns")
                .contains_key(&run_s.id)
        );
        assert_eq!(manual_count(&run_s.id), 1);
        let turns = db.list_turns(&run_s.id).expect("turns");
        assert_eq!(
            turns
                .iter()
                .find(|t| t.id == queued_id)
                .map(|t| t.status.as_str()),
            Some("running")
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn empty_side_chat_rejects_disabled_provider_without_creating_session() {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;

        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("in-memory db"));
        let data_dir =
            std::env::temp_dir().join(format!("af-side-chat-disabled-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&data_dir).expect("mkdir data_dir");
        fs::write(
            data_dir.join("settings.json"),
            r#"{"providers":{"disabled":["claude"]}}"#,
        )
        .expect("write settings");

        let (parent, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create parent");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "owner",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: b"{}",
        };

        let resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/side-chat", parent.id),
            &ctx,
        )
        .await
        .expect("side-chat route matched");
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(parsed["error"]["code"], "provider_disabled");
        assert_eq!(
            db.list_sessions(None, None, None, true)
                .expect("list")
                .len(),
            1
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn compact_route_forwards_focus_rejects_overlong_and_preserves_archived_guard() {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;
        use crate::runtime_state::ActiveTurnHandle;

        let data_dir =
            std::env::temp_dir().join(format!("af-compact-focus-route-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&data_dir).expect("data_dir");
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        macro_rules! make_ctx {
            ($body:expr) => {
                Batch3Context {
                    model_discovery: &model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state: &host_state,
                    ingress_mode: &ingress,
                    actor: "owner",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: $body,
                }
            };
        }

        let (bare_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create bare");
        let bare_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", bare_sess.id),
            &make_ctx!(b"{}"),
        )
        .await
        .expect("bare compact route");
        assert_eq!(bare_resp.status(), StatusCode::OK);
        assert_eq!(
            db.get_session_manual_compact_focus(&bare_sess.id)
                .expect("bare focus"),
            None
        );

        let (focus_sess, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create focus");
        let slash_body = serde_json::to_vec(&json!({
            "text": "/compact focus on auth migration"
        }))
        .expect("slash body");
        let focus_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", focus_sess.id),
            &make_ctx!(&slash_body),
        )
        .await
        .expect("focus compact route");
        assert_eq!(focus_resp.status(), StatusCode::OK);
        assert_eq!(
            db.get_session_manual_compact_focus(&focus_sess.id)
                .expect("focus value"),
            Some("focus on auth migration".to_string())
        );

        let (run_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create running");
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel();
        let (_done_tx, done_rx) = tokio::sync::oneshot::channel();
        b3.session
            .active_turns
            .lock()
            .expect("active_turns")
            .insert(
                run_sess.id.clone(),
                ActiveTurnHandle {
                    turn_id: "turn-running-focus".to_string(),
                    cancel_tx,
                    done_rx: Some(done_rx),
                    cli_settled_rx: None,
                    af_bound: false,
                },
            );
        let overlong_body = serde_json::to_vec(&json!({
            "focus": "x".repeat(af_desk_db::write_sessions::COMPACT_FOCUS_MAX_BYTES + 1)
        }))
        .expect("overlong body");
        let overlong_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", run_sess.id),
            &make_ctx!(&overlong_body),
        )
        .await
        .expect("overlong compact route");
        assert_eq!(overlong_resp.status(), StatusCode::BAD_REQUEST);
        let overlong_bytes = overlong_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let overlong_json: Value = serde_json::from_slice(&overlong_bytes).expect("json");
        assert_eq!(overlong_json["error"]["code"], "invalid_compact_focus");
        assert!(matches!(
            cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(
            !db.has_session_manual_compact_handoff_pending(&run_sess.id)
                .expect("pending")
        );

        let null_focus_body = serde_json::to_vec(&json!({ "focus": Value::Null })).expect("null");
        let null_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", run_sess.id),
            &make_ctx!(&null_focus_body),
        )
        .await
        .expect("null focus compact route");
        assert_eq!(null_resp.status(), StatusCode::BAD_REQUEST);
        let null_bytes = null_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let null_json: Value = serde_json::from_slice(&null_bytes).expect("json");
        assert_eq!(null_json["error"]["code"], "invalid_compact_focus");
        assert!(matches!(
            cancel_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(
            !db.has_session_manual_compact_handoff_pending(&run_sess.id)
                .expect("pending after null")
        );

        let (arch_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create archived");
        db.set_session_archived(&arch_sess.id, true)
            .expect("archive");
        let arch_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", arch_sess.id),
            &make_ctx!(&overlong_body),
        )
        .await
        .expect("archived compact route");
        assert_eq!(arch_resp.status(), StatusCode::CONFLICT);
        let arch_bytes = arch_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let arch_json: Value = serde_json::from_slice(&arch_bytes).expect("json");
        assert_eq!(arch_json["error"]["code"], "session_archived");

        let (pm_arch, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "pm", "cwd": "/tmp/ws" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create pm archived");
        db.set_session_archived(&pm_arch.id, true)
            .expect("archive pm");
        let pm_body = serde_json::to_vec(&json!({ "focus": "keep auth" })).expect("pm body");
        let pm_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/compact", pm_arch.id),
            &make_ctx!(&pm_body),
        )
        .await
        .expect("pm archived compact route");
        assert_eq!(pm_resp.status(), StatusCode::CONFLICT);
        let pm_bytes = pm_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let pm_json: Value = serde_json::from_slice(&pm_bytes).expect("json");
        assert_eq!(pm_json["error"]["code"], "role_session_archived");

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn session_service_tier_persistence_model_switch_reset_and_validation_errors() {
        use std::sync::Arc;

        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;

        let data_dir =
            std::env::temp_dir().join(format!("af-service-tier-route-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&data_dir).expect("data_dir");
        let db = Arc::new(af_desk_db::test_support::open_existing_install_in_memory());
        let cache_file = data_dir.join("provider-models-cache.json");
        let home_bin = data_dir.join("codex-mock");
        fs::write(&home_bin, "#!/bin/sh\n").expect("mock bin");
        let meta = fs::metadata(&home_bin).expect("meta");
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        fs::write(
            &cache_file,
            serde_json::to_string(&json!({
                "version": 2,
                "providers": {
                    "codex": {
                        "provider": "codex",
                        "fingerprint": {
                            "binaryPath": home_bin.display().to_string(),
                            "fileSizeBytes": meta.len(),
                            "mtimeUnixSecs": mtime
                        },
                        "status": "live",
                        "fetchedAt": "2026-12-29T00:00:00Z",
                        "models": [
                            {
                                "id": "gpt-5.4",
                                "label": "GPT-5.4",
                                "efforts": ["low", "high"],
                                "defaultEffort": "high",
                                "serviceTiers": [{ "id": "fast", "label": "Fast" }],
                                "isDefault": true
                            },
                            {
                                "id": "gpt-5-mini",
                                "label": "GPT-5 mini",
                                "efforts": ["low"],
                                "defaultEffort": "low",
                                "serviceTiers": [],
                                "isDefault": false
                            }
                        ]
                    }
                }
            }))
            .expect("cache json"),
        )
        .expect("write cache");
        let model_discovery =
            ModelDiscoveryCache::new_with_isolation(Some(&data_dir), None, None, true);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        macro_rules! make_ctx {
            ($body:expr) => {
                Batch3Context {
                    model_discovery: &model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state: &host_state,
                    ingress_mode: &ingress,
                    actor: "owner",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: $body,
                }
            };
        }

        let (session, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "serviceTier": "fast",
                    "cwd": data_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        assert_eq!(session.service_tier.as_deref(), Some("fast"));

        let bad_syntax = serde_json::to_vec(&json!({ "serviceTier": "fast!!bad" })).expect("bad");
        let bad_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session.id),
            &make_ctx!(&bad_syntax),
        )
        .await
        .expect("bad syntax resp");
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
        let bad_json: Value = serde_json::from_slice(
            &bad_resp
                .into_body()
                .collect()
                .await
                .expect("bytes")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(bad_json["error"]["code"], "invalid_service_tier");

        let unsupported =
            serde_json::to_vec(&json!({ "serviceTier": "ultrafast" })).expect("unsupported");
        let unsup_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session.id),
            &make_ctx!(&unsupported),
        )
        .await
        .expect("unsupported resp");
        assert_eq!(unsup_resp.status(), StatusCode::BAD_REQUEST);
        let unsup_json: Value = serde_json::from_slice(
            &unsup_resp
                .into_body()
                .collect()
                .await
                .expect("bytes")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(unsup_json["error"]["code"], "unsupported_service_tier");

        let switch_model = serde_json::to_vec(&json!({ "model": "gpt-5-mini" })).expect("switch");
        let switch_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session.id),
            &make_ctx!(&switch_model),
        )
        .await
        .expect("switch resp");
        assert_eq!(switch_resp.status(), StatusCode::OK);
        let updated = db.get_session(&session.id).expect("updated");
        assert_eq!(updated.model.as_deref(), Some("gpt-5-mini"));
        assert!(
            updated.service_tier.is_none(),
            "switching to model without fast tier must reset service_tier"
        );

        let leading_dash = serde_json::to_vec(&json!({ "serviceTier": "--help" })).expect("dash");
        let dash_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session.id),
            &make_ctx!(&leading_dash),
        )
        .await
        .expect("dash resp");
        assert_eq!(dash_resp.status(), StatusCode::BAD_REQUEST);
        let dash_json: Value = serde_json::from_slice(
            &dash_resp
                .into_body()
                .collect()
                .await
                .expect("bytes")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(dash_json["error"]["code"], "invalid_service_tier");

        let (session_uncached, _) = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "serviceTier": "fast",
                    "cwd": data_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session_uncached");
        let empty_clear = serde_json::to_vec(&json!({
            "input": { "text": "   " },
            "serviceTier": null
        }))
        .expect("empty clear");
        let empty_resp = super::handle(
            &Method::POST,
            &format!("/sessions/{}/messages", session_uncached.id),
            &make_ctx!(&empty_clear),
        )
        .await
        .expect("empty resp");
        assert_eq!(empty_resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            db.get_session(&session_uncached.id)
                .expect("after empty msg")
                .service_tier
                .as_deref(),
            Some("fast"),
            "rejected empty_message turn must not mutate service_tier"
        );

        let switch_uncached =
            serde_json::to_vec(&json!({ "provider": "claude", "model": "claude-sonnet-4-5" }))
                .expect("uncached");
        let uncached_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session_uncached.id),
            &make_ctx!(&switch_uncached),
        )
        .await
        .expect("uncached resp");
        let uncached_status = uncached_resp.status();
        let uncached_bytes = uncached_resp
            .into_body()
            .collect()
            .await
            .expect("uncached bytes")
            .to_bytes();
        assert_eq!(
            uncached_status,
            StatusCode::OK,
            "uncached switch failed: {}",
            String::from_utf8_lossy(&uncached_bytes)
        );
        assert!(
            db.get_session(&session_uncached.id)
                .expect("after uncached switch")
                .service_tier
                .is_none(),
            "switching to uncached model without explicit serviceTier must reset service_tier"
        );

        let explicit_uncached =
            serde_json::to_vec(&json!({ "serviceTier": "fast" })).expect("explicit uncached");
        let exp_resp = super::handle(
            &Method::PATCH,
            &format!("/sessions/{}", session_uncached.id),
            &make_ctx!(&explicit_uncached),
        )
        .await
        .expect("exp resp");
        assert_eq!(exp_resp.status(), StatusCode::BAD_REQUEST);
        let exp_json: Value = serde_json::from_slice(
            &exp_resp
                .into_body()
                .collect()
                .await
                .expect("bytes")
                .to_bytes(),
        )
        .expect("json");
        assert_eq!(exp_json["error"]["code"], "unsupported_service_tier");

        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn queued_input_and_lift_queue_metadata_preserve_top_level_service_tier_and_effort() {
        use serde_json::{Value, json};

        let body = json!({
            "input": { "text": "hello" },
            "effort": "high",
            "serviceTier": "fast",
        });
        let mut raw = super::queued_input(body.clone());
        super::lift_queue_metadata(&body, &mut raw, true).expect("lift object");
        assert_eq!(raw["text"], "hello");
        assert_eq!(raw["effort"], "high");
        assert_eq!(raw["serviceTier"], "fast");

        let snake_body = json!({
            "input": { "text": "hello" },
            "service_tier": "fast",
        });
        let mut snake_raw = super::queued_input(snake_body.clone());
        super::lift_queue_metadata(&snake_body, &mut snake_raw, true).expect("lift snake");
        assert_eq!(snake_raw["serviceTier"], "fast");

        let str_body = json!({
            "input": "hello",
            "effort": "low",
            "serviceTier": "fast",
        });
        let mut str_raw = super::queued_input(str_body.clone());
        super::lift_queue_metadata(&str_body, &mut str_raw, true).expect("lift string");
        assert_eq!(str_raw["text"], "hello");
        assert_eq!(str_raw["effort"], "low");
        assert_eq!(str_raw["serviceTier"], "fast");

        let null_body = json!({
            "input": { "text": "hello" },
            "serviceTier": null,
        });
        let mut null_raw = super::queued_input(null_body.clone());
        super::lift_queue_metadata(&null_body, &mut null_raw, true).expect("lift null");
        assert!(null_raw.get("serviceTier").is_some_and(Value::is_null));

        let inner_wins = json!({
            "input": { "text": "hello", "effort": "low", "service_tier": "standard" },
            "effort": "high",
            "serviceTier": "fast",
        });
        let mut inner_raw = super::queued_input(inner_wins.clone());
        super::lift_queue_metadata(&inner_wins, &mut inner_raw, true).expect("lift inner wins");
        assert_eq!(inner_raw["effort"], "low");
        assert_eq!(inner_raw["service_tier"], "standard");
        assert!(inner_raw.get("serviceTier").is_none());
    }

    #[tokio::test]
    async fn http_fork_copies_clears_and_validates_service_tier() {
        use std::sync::Arc;

        use af_desk_db::DeskDb;
        use http::{Method, StatusCode};
        use http_body_util::BodyExt;
        use serde_json::{Value, json};

        use crate::auth::IngressMode;
        use crate::batch2_state::Batch2State;
        use crate::config::HostMode;
        use crate::event_hub::Batch4State;
        use crate::model_discovery::ModelDiscoveryCache;
        use crate::routes_batch3::{Batch3Context, Batch3State};
        use crate::routes_wave0::HostRuntimeState;

        let root = std::env::temp_dir().join(format!("af-http-fork-tier-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data_dir");
        fs::create_dir_all(&repo_dir).expect("repo_dir");

        let run_git = |args: &[&str]| {
            let status = crate::git_env::git_std_command()
                .args(args)
                .current_dir(&repo_dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?} failed");
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        run_git(&["commit", "--allow-empty", "-m", "init"]);

        let cache_file = data_dir.join("provider-models-cache.json");
        let home_bin = data_dir.join("codex-mock");
        fs::write(&home_bin, "#!/bin/sh\n").expect("mock bin");
        let meta = fs::metadata(&home_bin).expect("meta");
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        fs::write(
            &cache_file,
            serde_json::to_string(&json!({
                "version": 2,
                "providers": {
                    "codex": {
                        "provider": "codex",
                        "fingerprint": {
                            "binaryPath": home_bin.display().to_string(),
                            "fileSizeBytes": meta.len(),
                            "mtimeUnixSecs": mtime
                        },
                        "status": "live",
                        "fetchedAt": "2026-12-29T00:00:00Z",
                        "models": [
                            {
                                "id": "gpt-5.4",
                                "label": "GPT-5.4",
                                "efforts": ["low", "high"],
                                "defaultEffort": "high",
                                "serviceTiers": [{ "id": "fast", "label": "Fast" }],
                                "isDefault": true
                            },
                            {
                                "id": "gpt-5-mini",
                                "label": "GPT-5 mini",
                                "efforts": ["low"],
                                "defaultEffort": "low",
                                "serviceTiers": [],
                                "isDefault": false
                            }
                        ]
                    }
                }
            }))
            .expect("cache json"),
        )
        .expect("write cache");

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let (project, _) = db
            .create_project(&json!({
                "name": "fork-tier",
                "slug": "fork-tier",
                "path": repo_dir.display().to_string()
            }))
            .expect("project");
        let (source_fast, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "serviceTier": "fast",
                    "cwd": repo_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("source_fast");
        let (source_mini, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "codex",
                    "model": "gpt-5-mini",
                    "cwd": repo_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("source_mini");

        let model_discovery =
            ModelDiscoveryCache::new_with_isolation(Some(&data_dir), None, None, true);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let mut worktrees_to_clean = Vec::new();
        macro_rules! post_fork {
            ($sid:expr, $payload:expr) => {{
                let bytes = serde_json::to_vec(&$payload).expect("payload bytes");
                let ctx = Batch3Context {
                    model_discovery: &model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state: &host_state,
                    ingress_mode: &ingress,
                    actor: "owner",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &bytes,
                };
                let resp = super::handle(&Method::POST, &format!("/sessions/{}/fork", $sid), &ctx)
                    .await
                    .expect("fork resp");
                let status = resp.status();
                let body_bytes = resp
                    .into_body()
                    .collect()
                    .await
                    .expect("resp bytes")
                    .to_bytes();
                let json: Value = serde_json::from_slice(&body_bytes).expect("resp json");
                if let Some(wt) = json["session"]["worktreePath"].as_str() {
                    worktrees_to_clean.push(std::path::PathBuf::from(wt));
                }
                (status, json)
            }};
        }

        let (st, j) = post_fork!(&source_fast.id, json!({ "serviceTier": "fast!!bad" }));
        assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
        assert_eq!(j["error"]["code"], "invalid_service_tier");

        let (st, j) = post_fork!(&source_fast.id, json!({ "serviceTier": "ultrafast" }));
        assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
        assert_eq!(j["error"]["code"], "unsupported_service_tier");

        let (st, j) = post_fork!(
            &source_fast.id,
            json!({ "model": "gpt-5-mini", "serviceTier": "fast" })
        );
        assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
        assert_eq!(j["error"]["code"], "unsupported_service_tier");

        let (st, j) = post_fork!(&source_fast.id, json!({}));
        assert_eq!(st, StatusCode::CREATED, "{j}");
        assert_eq!(j["session"]["serviceTier"], "fast");

        let (st, j) = post_fork!(&source_fast.id, json!({ "model": "gpt-5-mini" }));
        assert_eq!(st, StatusCode::CREATED, "{j}");
        assert!(j["session"]["serviceTier"].is_null(), "{j}");

        let (st, j) = post_fork!(&source_fast.id, json!({ "serviceTier": "standard" }));
        assert_eq!(st, StatusCode::CREATED, "{j}");
        assert!(j["session"]["serviceTier"].is_null(), "{j}");

        let (st, j) = post_fork!(
            &source_mini.id,
            json!({ "model": "gpt-5.4", "serviceTier": "fast" })
        );
        assert_eq!(st, StatusCode::CREATED, "{j}");
        assert_eq!(j["session"]["serviceTier"], "fast");

        let (source_race, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "codex",
                    "model": "gpt-5.4",
                    "serviceTier": "fast",
                    "cwd": repo_dir.display().to_string()
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("source_race");
        let held_guard = b3.session_lock(&source_race.id).lock_owned().await;
        let race_db = Arc::clone(&db);
        let race_b2 = Arc::clone(&b2);
        let race_b3 = Arc::clone(&b3);
        let race_b4 = Arc::clone(&b4);
        let race_data_dir = data_dir.clone();
        let race_sid = source_race.id.clone();
        let fork_task = tokio::spawn(async move {
            let model_discovery =
                ModelDiscoveryCache::new_with_isolation(Some(&race_data_dir), None, None, true);
            let bytes = serde_json::to_vec(&json!({ "serviceTier": "fast" })).expect("payload");
            let host_state = HostRuntimeState::new(HostMode::Normal);
            let ingress = IngressMode::Local;
            let ctx = Batch3Context {
                model_discovery: &model_discovery,
                db: &race_db,
                b2: &race_b2,
                state: &race_b3,
                realtime: &race_b4,
                data_dir: &race_data_dir,
                host_state: &host_state,
                ingress_mode: &ingress,
                actor: "owner",
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: None,
                raw_query: None,
                body: &bytes,
            };
            let resp = super::handle(&Method::POST, &format!("/sessions/{race_sid}/fork"), &ctx)
                .await
                .expect("fork resp");
            let status = resp.status();
            let body_bytes = resp
                .into_body()
                .collect()
                .await
                .expect("resp bytes")
                .to_bytes();
            let json: Value = serde_json::from_slice(&body_bytes).expect("resp json");
            (status, json)
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        db.update_session(
            &source_race.id,
            &json!({ "model": "gpt-5-mini", "serviceTier": Value::Null }),
        )
        .expect("switch model");
        drop(held_guard);
        let (st, j) = fork_task.await.expect("fork join");
        if let Some(wt) = j["session"]["worktreePath"].as_str() {
            worktrees_to_clean.push(std::path::PathBuf::from(wt));
        }
        assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
        assert_eq!(j["error"]["code"], "unsupported_service_tier", "{j}");

        for wt in worktrees_to_clean {
            let _ = fs::remove_dir_all(wt);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_attachment_error_maps_status_codes_accurately() {
        use super::{AttachmentError, DbError, StatusCode, attachment_error_to_db_error};
        let bad = attachment_error_to_db_error(AttachmentError::new(
            StatusCode::BAD_REQUEST,
            "duplicate_attachment",
            "dup",
        ));
        assert!(matches!(
            bad,
            DbError::InvalidInput {
                code: "duplicate_attachment",
                ..
            }
        ));
        let bad_resp = crate::http_primitives::db_error_response_opts(bad, None, true);
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

        let too_large = attachment_error_to_db_error(AttachmentError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "attachment_too_large",
            "big",
        ));
        assert!(matches!(
            too_large,
            DbError::InvalidInput {
                code: "attachment_too_large",
                ..
            }
        ));
        let too_large_resp = crate::http_primitives::db_error_response_opts(too_large, None, true);
        assert_eq!(too_large_resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

        let conflict = attachment_error_to_db_error(AttachmentError::new(
            StatusCode::CONFLICT,
            "attachment_unavailable",
            "gone",
        ));
        assert!(matches!(
            conflict,
            DbError::Conflict {
                code: "attachment_unavailable",
                ..
            }
        ));
        let conflict_resp = crate::http_primitives::db_error_response_opts(conflict, None, true);
        assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn r2_turn_tx_hook_rolls_back_turn_and_skips_publish_on_flag_error() {
        use super::{Value, register_saved_attachments_as_artifacts_on_tx};
        let root =
            std::env::temp_dir().join(format!("af-r2-turn-tx-{}", af_desk_db::write::new_uuid()));
        let sess_dir = root.join("chat-attachments/sessions/s-r2-tx");
        fs::create_dir_all(&sess_dir).expect("mkdir sess");
        let db = af_desk_db::DeskDb::open_in_memory(Some(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../af-desk-db/migrations"
        ))))
        .expect("open db");
        let created = db
            .create_session(
                &json!({
                    "provider": "codex",
                    "role": "worker",
                    "cwd": root.to_string_lossy(),
                    "title": "R2 Tx Atomicity"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create session");
        let sid = created.0.id;
        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_r2_non_num_flag
                 BEFORE INSERT ON desk_flags
                 WHEN NEW.key LIKE 'artifact_non_numberable:%'
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated flag failure');
                 END;",
            )?;
            Ok(())
        })
        .expect("create trigger");

        let jpeg_path = sess_dir.join("conv.jpg");
        fs::write(&jpeg_path, [0xff, 0xd8, 0xff, 0xd9]).expect("write temp source");
        let att_id = format!("r2-conv-{}", af_desk_db::write::new_uuid());
        let prepared = crate::chat_attachments::prepare_saved_attachments_for_registration(
            &root,
            &[crate::chat_attachments::SavedChatAttachment {
                id: att_id.clone(),
                name: "conv.jpg".to_string(),
                mime_type: "image/jpeg".to_string(),
                size_bytes: 4,
                path: jpeg_path,
                is_image: true,
                image_number: None,
            }],
        );
        assert_eq!(prepared.len(), 1);
        let mut publish_called = false;
        let prov_key = crate::policy_shadow::last_turn_provenance_key(&sid);
        let narrow = |prev: &str| Some(prev.to_string());
        let prior = af_desk_db::write_sessions::PriorFlagNarrow {
            key: &prov_key,
            narrow: &narrow,
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        let mut on_tx = |tx: &af_desk_db::rusqlite::Connection, resp: &Value| {
            let tid = resp.get("threadId").and_then(Value::as_str);
            let iid = resp.get("itemId").and_then(Value::as_str);
            register_saved_attachments_as_artifacts_on_tx(
                tx,
                None,
                Some(&sid),
                tid,
                iid,
                &prepared,
                now_ms,
            )
        };
        let mut publish = || {
            publish_called = true;
            Ok(())
        };
        let err = db.append_session_turn_with_sender_and_tier_on_tx(
            &sid,
            "messages",
            &json!({ "text": "must roll back" }),
            (
                None,
                &af_desk_db::write_sessions::TurnEffortPatch::Unchanged,
                &af_desk_db::write_sessions::TurnServiceTierPatch::Unchanged,
            ),
            (None, &prior, false),
            af_desk_db::write_sessions::SessionTurnHooks {
                on_tx: Some(&mut on_tx),
                publish: Some(&mut publish),
            },
            (af_desk_db::write_sessions::TurnOrigin::Owner, true, None),
        );
        assert!(err.is_err());
        assert!(!publish_called);
        let turn_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM turns WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count turns");
        assert_eq!(turn_count, 0);
        assert!(db.get_artifact(&att_id).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_valid_project_default_account_rejects_mismatch_disabled_archived_and_missing() {
        let root =
            std::env::temp_dir().join(format!("af-proj-default-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("mkdir");
        let db =
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db");
        let (project, _) = db
            .create_project(&json!({ "name": "Default Guard", "path": root.to_str().unwrap() }))
            .expect("create project");

        db.create_provider_account(&json!({
            "id": "acc-codex-ok",
            "providerKind": "codex",
            "label": "Codex OK",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
        }))
        .expect("create codex ok");
        db.create_provider_account(&json!({
            "id": "acc-claude-other",
            "providerKind": "claude",
            "label": "Claude Other",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
        }))
        .expect("create claude other");
        db.create_provider_account(&json!({
            "id": "acc-codex-off",
            "providerKind": "codex",
            "label": "Codex Disabled",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": false,
        }))
        .expect("create codex off");
        db.create_provider_account(&json!({
            "id": "acc-codex-arch",
            "providerKind": "codex",
            "label": "Codex Archived",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "enabled": true,
        }))
        .expect("create codex arch");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET archived_at = '2026-12-29T00:00:00Z' WHERE id = 'acc-codex-arch'",
                [],
            )?;
            Ok(())
        })
        .expect("archive codex account");

        let set_default = |acc_id: &str| {
            let encoded = serde_json::to_string(&json!({ "codex": acc_id })).expect("encode");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE projects SET default_accounts_json = ?1 WHERE id = ?2",
                    af_desk_db::rusqlite::params![encoded, project.id],
                )?;
                Ok(())
            })
            .expect("update default_accounts_json");
        };

        set_default("acc-codex-ok");
        assert_eq!(
            super::resolve_valid_project_default_account(&db, Some(&project.id), "codex")
                .as_deref(),
            Some("acc-codex-ok")
        );

        set_default("acc-claude-other");
        assert_eq!(
            super::resolve_valid_project_default_account(&db, Some(&project.id), "codex"),
            None
        );

        set_default("acc-codex-off");
        assert_eq!(
            super::resolve_valid_project_default_account(&db, Some(&project.id), "codex"),
            None
        );

        set_default("acc-codex-arch");
        assert_eq!(
            super::resolve_valid_project_default_account(&db, Some(&project.id), "codex"),
            None
        );

        set_default("acc-missing");
        assert_eq!(
            super::resolve_valid_project_default_account(&db, Some(&project.id), "codex"),
            None
        );

        let _ = db.close();
        let _ = fs::remove_dir_all(&root);
    }
}
