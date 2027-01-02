use std::path::PathBuf;

use af_desk_db::limit_resume::{
    CancelLimitReservationOutcome, ChangeLimitReservationInput, LimitNotificationCheck,
    LimitReservationTargetMode, LimitResumeCheck, LimitResumeMode, LimitSessionViews,
    PendingLimitChange,
};
use af_desk_db::settings::{EffectiveSessionsLimitPolicy, LimitResumePolicyBlockReason};
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::PolicyDenyReason;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::IngressMode;
use crate::capability::pm_work_tasks_enabled_for_data_dir;
use crate::encrypted_remote_ingress::REMOTE_SCOPE_DESKTOP_ATTACH;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, db_error_response_opts, is_owner_approval_actor,
    run_db,
};
use crate::limit_resume::{LimitResumePolicyCheckError, authorize_session_for_limit_resume_on_db};
use crate::mobile_project_scope::session_in_scope;
use crate::policy_shadow::{TurnProvenance, stop_deny_db_error};
use crate::provider_headroom::session_has_headroom_selection_confirmed;
use crate::recall_scope::RecallProjectScope;
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::session_extensions::{effective_sessions_limit_policy, limit_session_views};
use crate::session_runner::next_turn_account;

const MAX_IDENTIFIER_BYTES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitResumeChangeMode {
    Notify,
    AutoResume,
}

impl LimitResumeChangeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }

    const fn to_db_mode(self) -> LimitReservationTargetMode {
        match self {
            Self::Notify => LimitReservationTargetMode::Notify,
            Self::AutoResume => LimitReservationTargetMode::AutoResume,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelLimitResumeInput {
    pub session_id: String,
    pub failed_turn_id: String,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeLimitResumeInput {
    pub session_id: String,
    pub failed_turn_id: String,
    pub mode: LimitResumeChangeMode,
    pub expected_revision: String,
    pub is_owner: bool,
    pub actor: String,
    pub host_mode: HostMode,
    pub data_dir: PathBuf,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LimitResumeMutationOutcome {
    pub payload: Value,
    pub changed: bool,
}

#[derive(Debug)]
pub enum LimitResumeMutationError {
    SessionNotFound,
    OwnerRequired,
    AlreadyStarted,
    AlreadyNotified,
    NotPending,
    SettingsUnreadable,
    PolicyDenied(PolicyDenyReason),
    BackendUnavailable,
    Db(DbError),
}

pub trait LimitResumeReservationBackend: Send + Sync + 'static {
    fn cancel_reservation(
        &self,
        db: &DeskDb,
        input: CancelLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError>;

    fn change_reservation(
        &self,
        db: &DeskDb,
        input: ChangeLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DeskDbLimitResumeBackend;

fn map_db_mutation_error(err: DbError) -> LimitResumeMutationError {
    match err {
        DbError::NotFound { .. } => LimitResumeMutationError::SessionNotFound,
        DbError::Conflict {
            code: "limit_resume_already_started",
            ..
        } => LimitResumeMutationError::AlreadyStarted,
        DbError::Conflict {
            code: "limit_resume_already_notified",
            ..
        } => LimitResumeMutationError::AlreadyNotified,
        DbError::Conflict {
            code: "limit_resume_not_pending",
            ..
        } => LimitResumeMutationError::NotPending,
        other => LimitResumeMutationError::Db(other),
    }
}

fn mutation_payload(session_id: &str, failed_turn_id: &str, views: LimitSessionViews) -> Value {
    let mut payload = json!({
        "ok": true,
        "sessionId": session_id,
        "failedTurnId": failed_turn_id,
        "limitResume": views.limit_resume,
    });
    if !views.limit_notification.is_null() {
        payload["limitNotification"] = views.limit_notification;
    }
    payload
}

fn authorize_auto_resume_change_on_db(
    db: &DeskDb,
    session: &SessionRecord,
    pending: &PendingLimitChange,
    input: &ChangeLimitResumeInput,
) -> Result<(), LimitResumeMutationError> {
    if session_has_headroom_selection_confirmed(session.start_meta.as_ref()) {
        return Err(LimitResumeMutationError::NotPending);
    }
    if db
        .pm_work_task_for_session(&input.session_id)
        .map_err(map_db_mutation_error)?
        .is_some()
        && !pm_work_tasks_enabled_for_data_dir(Some(&input.data_dir))
    {
        return Err(LimitResumeMutationError::NotPending);
    }
    let provenance =
        TurnProvenance::decode(&pending.provenance).unwrap_or_else(TurnProvenance::narrowest);
    match authorize_session_for_limit_resume_on_db(
        db,
        &input.data_dir,
        input.host_mode,
        &input.session_id,
        Some(pending.estop_epoch),
        provenance,
    ) {
        Ok(_) => Ok(()),
        Err(LimitResumePolicyCheckError::SettingsUnreadable) => {
            Err(LimitResumeMutationError::SettingsUnreadable)
        }
        Err(LimitResumePolicyCheckError::HeadroomConfirmed) => {
            Err(LimitResumeMutationError::NotPending)
        }
        Err(LimitResumePolicyCheckError::PolicyDenied(reason)) => {
            Err(LimitResumeMutationError::PolicyDenied(reason))
        }
        Err(LimitResumePolicyCheckError::Db(err)) => Err(map_db_mutation_error(err)),
    }
}

impl LimitResumeReservationBackend for DeskDbLimitResumeBackend {
    fn cancel_reservation(
        &self,
        db: &DeskDb,
        input: CancelLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
        let outcome = db
            .cancel_limit_reservation(&input.session_id, &input.failed_turn_id)
            .map_err(map_db_mutation_error)?;
        let changed = matches!(outcome, CancelLimitReservationOutcome::Cancelled { .. });
        let views = limit_session_views(db, &input.data_dir, &input.session_id)
            .map_err(map_db_mutation_error)?;
        Ok(LimitResumeMutationOutcome {
            payload: mutation_payload(&input.session_id, &input.failed_turn_id, views),
            changed,
        })
    }

    fn change_reservation(
        &self,
        db: &DeskDb,
        input: ChangeLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
        if input.mode == LimitResumeChangeMode::AutoResume && !input.is_owner {
            return Err(LimitResumeMutationError::OwnerRequired);
        }
        if let Some(settled) = db
            .limit_reservation_settled_conflict(&input.session_id, &input.failed_turn_id)
            .map_err(map_db_mutation_error)?
        {
            return Err(map_db_mutation_error(settled));
        }
        if let EffectiveSessionsLimitPolicy::Withheld(reason) =
            effective_sessions_limit_policy(db, &input.data_dir)
        {
            return Err(match reason {
                LimitResumePolicyBlockReason::SettingsUnreadable
                | LimitResumePolicyBlockReason::InstallOriginUnknown
                | LimitResumePolicyBlockReason::PendingRollbackReconciliation
                | LimitResumePolicyBlockReason::RollbackRecordInvalid => {
                    LimitResumeMutationError::SettingsUnreadable
                }
            });
        }
        let session = db
            .get_session(&input.session_id)
            .map_err(map_db_mutation_error)?;
        let (is_estop, _, current_estop_epoch) =
            db.get_estop_state().map_err(map_db_mutation_error)?;
        if input.mode == LimitResumeChangeMode::AutoResume {
            if input.host_mode != HostMode::Normal {
                return Err(LimitResumeMutationError::PolicyDenied(
                    PolicyDenyReason::HostBootHold,
                ));
            }
            if is_estop {
                return Err(LimitResumeMutationError::PolicyDenied(
                    PolicyDenyReason::EstopActive,
                ));
            }
        }
        if input.expected_revision.trim().is_empty() {
            return Err(LimitResumeMutationError::NotPending);
        }
        let Some(pending) = db
            .pending_limit_change(&input.session_id, &input.failed_turn_id)
            .map_err(map_db_mutation_error)?
        else {
            return Err(LimitResumeMutationError::NotPending);
        };
        if pending.revision != input.expected_revision {
            return Err(LimitResumeMutationError::NotPending);
        }
        if input.mode == LimitResumeChangeMode::AutoResume
            && !session.is_af_bound()
            && current_estop_epoch != pending.estop_epoch
        {
            return Err(LimitResumeMutationError::PolicyDenied(
                PolicyDenyReason::EstopActive,
            ));
        }
        match pending.source {
            LimitReservationTargetMode::AutoResume => {
                if !matches!(
                    db.check_limit_resume(
                        &input.session_id,
                        &input.failed_turn_id,
                        input.now,
                        next_turn_account,
                    )
                    .map_err(map_db_mutation_error)?,
                    LimitResumeCheck::Ready(_)
                ) {
                    return Err(LimitResumeMutationError::NotPending);
                }
            }
            LimitReservationTargetMode::Notify => {
                if !matches!(
                    db.check_limit_notification_for_mode(
                        &input.session_id,
                        &input.failed_turn_id,
                        input.now,
                        LimitResumeMode::Notify,
                        next_turn_account,
                    )
                    .map_err(map_db_mutation_error)?,
                    LimitNotificationCheck::Ready(_)
                ) {
                    return Err(LimitResumeMutationError::NotPending);
                }
            }
        }
        if input.mode == LimitResumeChangeMode::AutoResume {
            if pending.attempts_exhausted {
                return Err(LimitResumeMutationError::Db(DbError::Conflict {
                    code: "attempts_exhausted",
                    message: "Consecutive usage-limit failures exceeded the auto-resume limit"
                        .to_string(),
                }));
            }
            authorize_auto_resume_change_on_db(db, &session, &pending, &input)?;
        }
        let _ = db
            .change_limit_reservation(ChangeLimitReservationInput {
                session_id: &input.session_id,
                failed_turn_id: &input.failed_turn_id,
                mode: input.mode.to_db_mode(),
                expected_revision: &input.expected_revision,
                now: input.now,
                account_of: next_turn_account,
            })
            .map_err(map_db_mutation_error)?;
        let views = limit_session_views(db, &input.data_dir, &input.session_id)
            .map_err(map_db_mutation_error)?;
        Ok(LimitResumeMutationOutcome {
            payload: mutation_payload(&input.session_id, &input.failed_turn_id, views),
            changed: true,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelLimitResumeRequest {
    failed_turn_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeLimitResumeRequest {
    failed_turn_id: String,
    mode: String,
    expected_revision: String,
}

struct ValidatedChangeRequest {
    failed_turn_id: String,
    mode: LimitResumeChangeMode,
    expected_revision: String,
}

pub(super) fn is_mobile_readonly(actor: &str) -> bool {
    actor == SCOPE_MOBILE_READONLY || actor.starts_with("mobile:readonly:")
}

fn is_mobile_standard(actor: &str) -> bool {
    actor == SCOPE_MOBILE_STANDARD || actor.starts_with("mobile:standard:")
}

pub(super) fn may_write_session_reservation(ctx: &Batch3Context<'_>) -> bool {
    is_owner_approval_actor(ctx.actor)
        || is_mobile_standard(ctx.actor)
        || (ctx.actor == REMOTE_SCOPE_DESKTOP_ATTACH
            && matches!(ctx.ingress_mode, IngressMode::EncryptedRemote { .. }))
}

fn check_actor_and_scope(
    ctx: &Batch3Context<'_>,
) -> Result<RecallProjectScope, Box<Response<Full<Bytes>>>> {
    if ctx.actor == "anonymous" || ctx.actor.trim().is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Authentication required",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if is_mobile_readonly(ctx.actor) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile sessions cannot modify limit resume reservations.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if !may_write_session_reservation(ctx) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This actor is not permitted to modify limit resume reservations.",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    recall_scope_for_request(ctx)
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))
}

fn session_not_found_db_error(sid: &str) -> DbError {
    DbError::NotFound {
        code: "session_not_found",
        message: format!("No such session {sid}"),
    }
}

fn ensure_session_in_scope(
    db: &DeskDb,
    scope: &RecallProjectScope,
    sid: &str,
) -> Result<(), DbError> {
    if scope.is_restricted() {
        let aliases = Registry::aliases(db)?;
        if !session_in_scope(db, &aliases, scope, sid)? {
            return Err(session_not_found_db_error(sid));
        }
    }
    let session = db.get_session(sid)?;
    if session.wire_role().is_none() {
        return Err(session_not_found_db_error(sid));
    }
    Ok(())
}

fn is_valid_strict_token(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_IDENTIFIER_BYTES
        && raw.trim() == raw
        && !raw.chars().any(char::is_control)
}

fn parse_change_mode(raw: &str) -> Option<LimitResumeChangeMode> {
    match raw {
        "notify" => Some(LimitResumeChangeMode::Notify),
        "auto_resume" => Some(LimitResumeChangeMode::AutoResume),
        _ => None,
    }
}

fn invalid_request_response(ctx: &Batch3Context<'_>, message: &str) -> Box<Response<Full<Bytes>>> {
    Box::new(json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        message,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn parse_cancel_request(ctx: &Batch3Context<'_>) -> Result<String, Box<Response<Full<Bytes>>>> {
    if !ctx.body.trim_ascii_start().starts_with(b"{") {
        return Err(invalid_request_response(
            ctx,
            "Invalid limit resume cancel request body.",
        ));
    }
    let parsed: CancelLimitResumeRequest = serde_json::from_slice(ctx.body)
        .map_err(|_| invalid_request_response(ctx, "Invalid limit resume cancel request body."))?;
    if !is_valid_strict_token(&parsed.failed_turn_id) {
        return Err(invalid_request_response(
            ctx,
            "Field 'failedTurnId' must be a valid non-empty identifier.",
        ));
    }
    Ok(parsed.failed_turn_id)
}

fn parse_change_request(
    ctx: &Batch3Context<'_>,
) -> Result<ValidatedChangeRequest, Box<Response<Full<Bytes>>>> {
    if !ctx.body.trim_ascii_start().starts_with(b"{") {
        return Err(invalid_request_response(
            ctx,
            "Invalid limit resume change request body.",
        ));
    }
    let parsed: ChangeLimitResumeRequest = serde_json::from_slice(ctx.body)
        .map_err(|_| invalid_request_response(ctx, "Invalid limit resume change request body."))?;
    if !is_valid_strict_token(&parsed.failed_turn_id) {
        return Err(invalid_request_response(
            ctx,
            "Field 'failedTurnId' must be a valid non-empty identifier.",
        ));
    }
    let Some(mode) = parse_change_mode(&parsed.mode) else {
        return Err(invalid_request_response(
            ctx,
            "Field 'mode' must be 'notify' or 'auto_resume'.",
        ));
    };
    if !is_valid_strict_token(&parsed.expected_revision) {
        return Err(invalid_request_response(
            ctx,
            "Field 'expectedRevision' must be a non-empty revision string.",
        ));
    }
    Ok(ValidatedChangeRequest {
        failed_turn_id: parsed.failed_turn_id,
        mode,
        expected_revision: parsed.expected_revision,
    })
}

fn map_scope_error(err: DbError) -> LimitResumeMutationError {
    match err {
        DbError::NotFound { .. } => LimitResumeMutationError::SessionNotFound,
        other => LimitResumeMutationError::Db(other),
    }
}

fn mutation_error_response(
    sid: &str,
    err: LimitResumeMutationError,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        LimitResumeMutationError::SessionNotFound => json_error_opts(
            StatusCode::NOT_FOUND,
            "session_not_found",
            &format!("No such session {sid}"),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::OwnerRequired => json_error_opts(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the owner can switch a limit reservation to automatic resume.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::AlreadyStarted => json_error_opts(
            StatusCode::CONFLICT,
            "limit_resume_already_started",
            "Limit resume turn has already started.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::AlreadyNotified => json_error_opts(
            StatusCode::CONFLICT,
            "limit_resume_already_notified",
            "Limit reset notification has already been sent.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::NotPending => json_error_opts(
            StatusCode::CONFLICT,
            "limit_resume_not_pending",
            "Limit resume reservation is no longer pending.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::SettingsUnreadable => json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "settings_unreadable",
            "Unable to read settings.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::PolicyDenied(reason) => {
            db_error_response_opts(stop_deny_db_error(reason), ctx.csp_host, ctx.skip_csp)
        }
        LimitResumeMutationError::BackendUnavailable => json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "Limit resume reservation update is not available yet.",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        LimitResumeMutationError::Db(err) => {
            db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)
        }
    }
}

pub async fn handle_session_limit_resume_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    handle_session_limit_resume_route_with_backend(
        method,
        sid,
        action,
        ctx,
        DeskDbLimitResumeBackend,
    )
    .await
}

pub async fn handle_session_limit_resume_route_with_backend<B: LimitResumeReservationBackend>(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &Batch3Context<'_>,
    backend: B,
) -> Option<Response<Full<Bytes>>> {
    if *method != Method::POST {
        return None;
    }
    match action {
        "limit-resume/cancel" => Some(handle_cancel_limit_resume(ctx, sid, backend).await),
        "limit-resume/change" => Some(handle_change_limit_resume(ctx, sid, backend).await),
        _ => None,
    }
}

async fn verify_session_visible_before_body(
    ctx: &Batch3Context<'_>,
    scope: &RecallProjectScope,
    sid: &str,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let scope_check = scope.clone();
    let sid_check = sid.to_string();
    let check = run_db(ctx.db, move |db| {
        ensure_session_in_scope(db, &scope_check, &sid_check)
    })
    .await;
    check.map_err(|err| Box::new(db_error_response_opts(err, ctx.csp_host, ctx.skip_csp)))
}

async fn handle_cancel_limit_resume<B: LimitResumeReservationBackend>(
    ctx: &Batch3Context<'_>,
    sid: String,
    backend: B,
) -> Response<Full<Bytes>> {
    let scope = match check_actor_and_scope(ctx) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    if let Err(resp) = verify_session_visible_before_body(ctx, &scope, &sid).await {
        return *resp;
    }
    let failed_turn_id = match parse_cancel_request(ctx) {
        Ok(id) => id,
        Err(resp) => return *resp,
    };
    let policy_guard = ctx.state.env.limit_resume_policy_lock.lock().await;
    let session_lock = ctx.state.session_lock(&sid);
    let session_guard = session_lock.lock().await;
    let sid_db = sid.clone();
    let data_dir = ctx.data_dir.to_path_buf();
    let res = run_db(ctx.db, move |db| {
        if let Err(err) = ensure_session_in_scope(db, &scope, &sid_db) {
            return Ok(Err(map_scope_error(err)));
        }
        Ok(backend.cancel_reservation(
            db,
            CancelLimitResumeInput {
                session_id: sid_db,
                failed_turn_id,
                data_dir,
            },
        ))
    })
    .await;
    drop(session_guard);
    drop(policy_guard);
    finalize_mutation_response(&sid, res, ctx).await
}

async fn handle_change_limit_resume<B: LimitResumeReservationBackend>(
    ctx: &Batch3Context<'_>,
    sid: String,
    backend: B,
) -> Response<Full<Bytes>> {
    let scope = match check_actor_and_scope(ctx) {
        Ok(scope) => scope,
        Err(resp) => return *resp,
    };
    if let Err(resp) = verify_session_visible_before_body(ctx, &scope, &sid).await {
        return *resp;
    }
    let req = match parse_change_request(ctx) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    let is_owner = is_owner_approval_actor(ctx.actor);
    if req.mode == LimitResumeChangeMode::AutoResume && !is_owner {
        return mutation_error_response(&sid, LimitResumeMutationError::OwnerRequired, ctx);
    }
    let policy_guard = ctx.state.env.limit_resume_policy_lock.lock().await;
    let session_lock = ctx.state.session_lock(&sid);
    let session_guard = session_lock.lock().await;
    let sid_db = sid.clone();
    let actor = ctx.actor.to_string();
    let host_mode = ctx.host_state.current_mode();
    let data_dir = ctx.data_dir.to_path_buf();
    let now = Utc::now();
    let res = run_db(ctx.db, move |db| {
        if let Err(err) = ensure_session_in_scope(db, &scope, &sid_db) {
            return Ok(Err(map_scope_error(err)));
        }
        Ok(backend.change_reservation(
            db,
            ChangeLimitResumeInput {
                session_id: sid_db,
                failed_turn_id: req.failed_turn_id,
                mode: req.mode,
                expected_revision: req.expected_revision,
                is_owner,
                actor,
                host_mode,
                data_dir,
                now,
            },
        ))
    })
    .await;
    drop(session_guard);
    drop(policy_guard);
    finalize_mutation_response(&sid, res, ctx).await
}

async fn finalize_mutation_response(
    sid: &str,
    res: Result<Result<LimitResumeMutationOutcome, LimitResumeMutationError>, DbError>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(Ok(outcome)) => {
            if outcome.changed {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                ctx.state.limit_resume_notify.notify_one();
            }
            json_response_opts(StatusCode::OK, &outcome.payload, ctx.csp_host, ctx.skip_csp)
        }
        Ok(Err(err)) => mutation_error_response(sid, err, ctx),
        Err(err) => db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use af_desk_db::DeskDb;
    use af_desk_db::limit_resume::{
        LimitFailureAction, LimitFailurePlan, LimitNotificationRequest, LimitResumeAccount,
        LimitResumeTarget, USAGE_LIMIT_CODE,
    };
    use af_desk_db::settings::LimitResumeInstallOrigin;
    use af_desk_db::write::AutomationRunSpec;
    use af_desk_db::write_sessions::{FailSessionTurnWithLimitPlanParams, TurnOrigin};
    use af_protocol::policy::{ElevationGrant, PolicyDenyReason};
    use chrono::{TimeDelta, Utc};
    use http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use super::{
        CancelLimitResumeInput, ChangeLimitResumeInput, LimitResumeMutationError,
        LimitResumeMutationOutcome, LimitResumeReservationBackend,
        handle_session_limit_resume_route_with_backend,
    };
    use crate::auth::IngressMode;
    use crate::batch2_state::{Batch2State, PairExchangeInput, QaNodeGrantScope};
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3};
    use crate::routes_wave0::HostRuntimeState;
    use crate::session_runner::next_turn_account;

    const OWNER: &str = "desktop_owner:local-human";

    struct Bench {
        dir: PathBuf,
        db: Arc<DeskDb>,
        project_a: String,
        session_a: String,
        session_b: String,
        b2: Arc<Batch2State>,
        b3: Arc<Batch3State>,
        b4: Arc<Batch4State>,
        model_discovery: ModelDiscoveryCache,
        host_state: HostRuntimeState,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .join(format!("af-limit-resume-routes-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("dir");
            let db = Arc::new(
                DeskDb::open(
                    &dir.join("desk.db"),
                    Some(&af_desk_db::test_support::migrations_dir()),
                )
                .expect("db"),
            );
            db.ensure_limit_resume_install_origin(LimitResumeInstallOrigin::VerifiedNewInstall)
                .expect("install origin");
            let project_a = db
                .create_project(
                    &json!({ "name": "Alpha", "path": dir.join("a").display().to_string() }),
                )
                .expect("proj a")
                .0
                .id;
            let project_b = db
                .create_project(
                    &json!({ "name": "Beta", "path": dir.join("b").display().to_string() }),
                )
                .expect("proj b")
                .0
                .id;
            let (session_a, _) = db
                .create_session(
                    &json!({ "projectId": project_a, "role": "worker", "provider": "claude" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("sess a");
            let (session_b, _) = db
                .create_session(
                    &json!({ "projectId": project_b, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("sess b");
            Self {
                dir,
                db,
                project_a,
                session_a: session_a.id,
                session_b: session_b.id,
                b2: Arc::new(Batch2State::default()),
                b3: Arc::new(Batch3State::default()),
                b4: Arc::new(Batch4State::default()),
                model_discovery: ModelDiscoveryCache::new(None),
                host_state: HostRuntimeState::new(HostMode::Normal),
            }
        }

        fn seed_pending_notification(&self, sid: &str) -> (String, String) {
            self.seed_pending_notification_with_provenance(
                sid,
                crate::policy_shadow::TurnProvenance::for_actor(OWNER).encode(),
            )
        }

        fn seed_pending_notification_with_provenance(
            &self,
            sid: &str,
            provenance: String,
        ) -> (String, String) {
            let turn = self
                .db
                .append_session_turn_message(
                    sid,
                    "messages",
                    &json!({ "text": "hello" }),
                    TurnOrigin::Owner,
                )
                .expect("append turn");
            let thread_id = turn["threadId"].as_str().expect("threadId").to_string();
            let turn_id = turn["turnId"].as_str().expect("turnId").to_string();
            let session = self.db.get_session(sid).expect("session");
            let accounts = self.db.list_provider_accounts().expect("accounts");
            let login_in_use = self
                .db
                .session_login_in_use(sid, &session.provider)
                .expect("login");
            let account = next_turn_account(&session, &accounts, login_in_use)
                .unwrap_or(LimitResumeAccount::default());
            let notify_at = Utc::now() + TimeDelta::minutes(10);
            self.db
                .fail_session_turn_with_limit_plan(FailSessionTurnWithLimitPlanParams {
                    session_id: sid,
                    thread_id: &thread_id,
                    turn_id: &turn_id,
                    error_code: USAGE_LIMIT_CODE,
                    error_message: "usage limit reached",
                    file_evidence: None,
                    limit: LimitFailurePlan {
                        resets_at: Some(notify_at.to_rfc3339()),
                        action: LimitFailureAction::Notify(LimitNotificationRequest {
                            notify_at: Ok(notify_at),
                            target: LimitResumeTarget::new(&session, account),
                            provenance,
                            turn_wake: None,
                        }),
                    },
                })
                .expect("fail turn");
            let views = crate::session_extensions::limit_session_views(&self.db, &self.dir, sid)
                .expect("views");
            let rev = views.limit_notification["revision"]
                .as_str()
                .expect("revision")
                .to_string();
            (turn_id, rev)
        }

        fn allowlist_seed_flag_exists(&self) -> bool {
            self.db
                .with_conn(|conn| {
                    let exists: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE key = 'provider_allowlist_seeded')",
                        [],
                        |row| row.get(0),
                    )?;
                    Ok(exists)
                })
                .expect("check seed flag")
        }

        fn pair_mobile(&self, scope: &str, project_ids: Vec<String>) -> String {
            let issued = self.b2.issue_pair_code_with_qa_grant(
                "host.local".to_string(),
                "env-1".to_string(),
                scope.to_string(),
                QaNodeGrantScope {
                    node_id: None,
                    project_ids,
                    platforms: vec![],
                },
            );
            self.b2
                .exchange_pair_code(PairExchangeInput {
                    code: issued.code,
                    device_name: "Phone".to_string(),
                    platform: Some("ios".to_string()),
                    requested_scope: Some(scope.to_string()),
                    env: Some("env-1".to_string()),
                    host: Some("host.local".to_string()),
                    biometric_public_key: None,
                    node_id: None,
                    requested_project_ids: None,
                    requested_platforms: None,
                })
                .expect("exchange")
                .session_token
        }

        fn ctx<'a>(
            &'a self,
            actor: &'a str,
            bearer_token: Option<&'a str>,
            ingress_mode: &'a IngressMode,
            body: &'a [u8],
        ) -> Batch3Context<'a> {
            Batch3Context {
                model_discovery: &self.model_discovery,
                db: &self.db,
                b2: &self.b2,
                state: &self.b3,
                realtime: &self.b4,
                data_dir: &self.dir,
                host_state: &self.host_state,
                ingress_mode,
                actor,
                install_token: "install",
                version: "0.0.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token,
                raw_query: None,
                body,
            }
        }

        async fn call_raw(
            &self,
            actor: &str,
            bearer_token: Option<&str>,
            method: Method,
            path: &str,
            body: &[u8],
        ) -> (StatusCode, Value) {
            let ingress = IngressMode::Local;
            let ctx = self.ctx(actor, bearer_token, &ingress, body);
            let reply = try_handle_batch3(&method, path, &ctx)
                .await
                .expect("handled");
            let status = reply.status();
            let raw = reply.into_body().collect().await.expect("body").to_bytes();
            (status, serde_json::from_slice(&raw).expect("json body"))
        }

        async fn call_json(
            &self,
            actor: &str,
            bearer_token: Option<&str>,
            method: Method,
            path: &str,
            body: &Value,
        ) -> (StatusCode, Value) {
            let bytes = body.to_string().into_bytes();
            self.call_raw(actor, bearer_token, method, path, &bytes)
                .await
        }
    }

    type CancelBackendFn = fn(
        &DeskDb,
        CancelLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError>;

    type ChangeBackendFn = fn(
        &DeskDb,
        ChangeLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError>;

    struct StubBackend {
        called: Arc<AtomicBool>,
        cancel_fn: CancelBackendFn,
        change_fn: ChangeBackendFn,
    }

    impl LimitResumeReservationBackend for StubBackend {
        fn cancel_reservation(
            &self,
            db: &DeskDb,
            input: CancelLimitResumeInput,
        ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
            self.called.store(true, Ordering::SeqCst);
            (self.cancel_fn)(db, input)
        }

        fn change_reservation(
            &self,
            db: &DeskDb,
            input: ChangeLimitResumeInput,
        ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
            self.called.store(true, Ordering::SeqCst);
            (self.change_fn)(db, input)
        }
    }

    fn stub_ok_cancel(
        _db: &DeskDb,
        input: CancelLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
        Ok(LimitResumeMutationOutcome {
            payload: json!({
                "ok": true,
                "sessionId": input.session_id,
                "failedTurnId": input.failed_turn_id,
            }),
            changed: true,
        })
    }

    fn stub_ok_change(
        _db: &DeskDb,
        input: ChangeLimitResumeInput,
    ) -> Result<LimitResumeMutationOutcome, LimitResumeMutationError> {
        Ok(LimitResumeMutationOutcome {
            payload: json!({
                "ok": true,
                "sessionId": input.session_id,
                "failedTurnId": input.failed_turn_id,
                "mode": input.mode.as_str(),
            }),
            changed: true,
        })
    }

    #[tokio::test]
    async fn limit_resume_routes_reject_readonly_unauthenticated_and_non_post() {
        let bench = Bench::new();
        let ro_tok = bench.pair_mobile("mobile:readonly", vec![bench.project_a.clone()]);
        let cancel_path = format!("/api/sessions/{}/limit-resume/cancel", bench.session_a);
        let change_path = format!("/api/sessions/{}/limit-resume/change", bench.session_a);

        for path in [&cancel_path, &change_path] {
            let (status, body) = bench
                .call_json("anonymous", None, Method::POST, path, &json!({}))
                .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert_eq!(body["error"]["code"], "unauthorized");

            let (status, body) = bench
                .call_json(
                    "mobile:readonly",
                    Some(&ro_tok),
                    Method::POST,
                    path,
                    &json!({}),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(body["error"]["code"], "forbidden");

            let (status, body) = bench
                .call_json("qa:node", None, Method::POST, path, &json!({}))
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(body["error"]["code"], "forbidden");

            let (status, body) = bench
                .call_json("mobile:standard", None, Method::POST, path, &json!({}))
                .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert_eq!(body["error"]["code"], "unauthorized");

            for method in [Method::GET, Method::PATCH, Method::PUT, Method::DELETE] {
                let ingress = IngressMode::Local;
                let ctx = bench.ctx(OWNER, None, &ingress, b"");
                assert!(
                    try_handle_batch3(&method, path, &ctx).await.is_none(),
                    "{method} {path} must not match"
                );
            }
        }
    }

    #[tokio::test]
    async fn project_scoped_mobile_hides_foreign_session_before_body_or_owner_checks() {
        let bench = Bench::new();
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let foreign_change = format!("/api/sessions/{}/limit-resume/change", bench.session_b);
        let missing_change = "/api/sessions/nonexistent-session/limit-resume/change";
        let foreign_cancel = format!("/api/sessions/{}/limit-resume/cancel", bench.session_b);

        let exec_payload = json!({
            "failedTurnId": "turn-1",
            "mode": "auto_resume",
            "expectedRevision": "rev-1"
        });
        let (foreign_status, foreign_body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &foreign_change,
                &exec_payload,
            )
            .await;
        let (missing_status, missing_body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                missing_change,
                &exec_payload,
            )
            .await;
        assert_eq!(foreign_status, StatusCode::NOT_FOUND);
        assert_eq!(missing_status, StatusCode::NOT_FOUND);
        assert_eq!(foreign_body["error"]["code"], "session_not_found");
        assert_eq!(missing_body["error"]["code"], "session_not_found");

        let (bad_status, bad_body) = bench
            .call_raw(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &foreign_cancel,
                b"{not-json-secret-value}",
            )
            .await;
        assert_eq!(bad_status, StatusCode::NOT_FOUND);
        assert_eq!(bad_body["error"]["code"], "session_not_found");
        assert!(!bad_body.to_string().contains("secret-value"));
    }

    #[tokio::test]
    async fn strict_input_validation_rejects_bad_payloads_without_echoing_input() {
        let bench = Bench::new();
        let cancel_path = format!("/api/sessions/{}/limit-resume/cancel", bench.session_a);
        let change_path = format!("/api/sessions/{}/limit-resume/change", bench.session_a);
        let sentinel = "leaky-input-marker-4739";

        for raw in [
            b"".as_slice(),
            b"[]",
            b"{\"unknownSecretField\":\"leaky-input-marker-4739\"}",
            b"{\"failedTurnId\":\"turn-1\",\"extra\":\"leaky-input-marker-4739\"}",
            b"{\"failedTurnId\":\"\"}",
            b"{\"failedTurnId\":\" turn-1 \"}",
            b"{\"failedTurnId\":\"turn-1\\n\"}",
            b"{invalid leaky-input-marker-4739",
        ] {
            let (status, body) = bench
                .call_raw(OWNER, None, Method::POST, &cancel_path, raw)
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"]["code"], "invalid_request");
            assert!(!body.to_string().contains(sentinel));
        }

        for raw in [
            b"".as_slice(),
            b"{}",
            b"{\"failedTurnId\":\"turn-1\",\"mode\":\"manual\",\"expectedRevision\":\"rev-1\"}",
            b"{\"failedTurnId\":\"turn-1\",\"mode\":\"leaky-input-marker-4739\",\"expectedRevision\":\"rev-1\"}",
            b"{\"failedTurnId\":\"turn-1\",\"mode\":\"notify\",\"expectedRevision\":\"\"}",
            b"{\"failedTurnId\":\"turn-1\",\"mode\":\"notify\",\"expectedRevision\":\" rev-1 \"}",
            b"{\"failedTurnId\":\"turn-1\",\"mode\":\"notify\",\"expectedRevision\":\"rev-1\",\"extra\":\"leaky-input-marker-4739\"}",
        ] {
            let (status, body) = bench
                .call_raw(OWNER, None, Method::POST, &change_path, raw)
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["error"]["code"], "invalid_request");
            assert!(!body.to_string().contains(sentinel));
        }
    }

    #[tokio::test]
    async fn db_wired_change_and_cancel_enforce_owner_revision_idempotency_and_read_errors() {
        let bench = Bench::new();
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let cancel_path = format!("/api/sessions/{}/limit-resume/cancel", bench.session_a);
        let change_path = format!("/api/sessions/{}/limit-resume/change", bench.session_a);
        let (turn_id, rev) = bench.seed_pending_notification(&bench.session_a);

        let (status, body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "owner_required");

        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": "stale-rev"
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "limit_resume_not_pending");

        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limitResume"]["state"], "scheduled");
        let exec_rev = body["limitResume"]["revision"]
            .as_str()
            .expect("exec revision")
            .to_string();
        assert_ne!(exec_rev, rev);

        std::fs::write(bench.dir.join("settings.json"), "{corrupt").expect("corrupt settings");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "notify",
                    "expectedRevision": exec_rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "settings_unreadable");
        assert_eq!(
            std::fs::read_to_string(bench.dir.join("settings.json")).expect("read settings"),
            "{corrupt"
        );
        std::fs::remove_file(bench.dir.join("settings.json")).expect("remove corrupt");

        let (status, body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "notify",
                    "expectedRevision": exec_rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limitResume"]["state"], "not_scheduled");
        assert_eq!(body["limitNotification"]["state"], "scheduled");

        let (status, body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &cancel_path,
                &json!({ "failedTurnId": turn_id }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limitNotification"]["state"], "not_scheduled");
        assert_eq!(body["limitNotification"]["reason"], "cancelled");

        let (status, body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &cancel_path,
                &json!({ "failedTurnId": turn_id }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limitNotification"]["reason"], "cancelled");
    }

    #[tokio::test]
    async fn session_lock_serializes_limit_resume_mutations() {
        let bench = Bench::new();
        let lock = bench.b3.session_lock(&bench.session_a);
        let guard = lock.lock().await;
        let called = Arc::new(AtomicBool::new(false));
        let backend = StubBackend {
            called: Arc::clone(&called),
            cancel_fn: stub_ok_cancel,
            change_fn: stub_ok_change,
        };
        let body = json!({ "failedTurnId": "turn-1" }).to_string();
        let ingress = IngressMode::Local;
        let ctx = bench.ctx(OWNER, None, &ingress, body.as_bytes());
        let fut = handle_session_limit_resume_route_with_backend(
            &Method::POST,
            bench.session_a.clone(),
            "limit-resume/cancel",
            &ctx,
            backend,
        );
        tokio::pin!(fut);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut fut)
                .await
                .is_err()
        );
        assert!(!called.load(Ordering::SeqCst));
        drop(guard);
        let resp = fut.await.expect("handled");
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn backend_errors_map_to_contract_http_responses() {
        let bench = Bench::new();
        let ingress = IngressMode::Local;
        let body = json!({
            "failedTurnId": "turn-1",
            "mode": "auto_resume",
            "expectedRevision": "rev-1"
        })
        .to_string();

        let cases: [(ChangeBackendFn, StatusCode, &str); 7] = [
            (
                |_, _| Err(LimitResumeMutationError::AlreadyStarted),
                StatusCode::CONFLICT,
                "limit_resume_already_started",
            ),
            (
                |_, _| Err(LimitResumeMutationError::AlreadyNotified),
                StatusCode::CONFLICT,
                "limit_resume_already_notified",
            ),
            (
                |_, _| Err(LimitResumeMutationError::NotPending),
                StatusCode::CONFLICT,
                "limit_resume_not_pending",
            ),
            (
                |_, _| Err(LimitResumeMutationError::OwnerRequired),
                StatusCode::FORBIDDEN,
                "owner_required",
            ),
            (
                |_, _| Err(LimitResumeMutationError::SettingsUnreadable),
                StatusCode::SERVICE_UNAVAILABLE,
                "settings_unreadable",
            ),
            (
                |_, _| {
                    Err(LimitResumeMutationError::PolicyDenied(
                        PolicyDenyReason::EstopActive,
                    ))
                },
                StatusCode::FORBIDDEN,
                "estop_active",
            ),
            (
                |_, _| {
                    Err(LimitResumeMutationError::PolicyDenied(
                        PolicyDenyReason::HostBootHold,
                    ))
                },
                StatusCode::CONFLICT,
                "host_boot_hold",
            ),
        ];

        for (change_fn, expected_status, expected_code) in cases {
            let called = Arc::new(AtomicBool::new(false));
            let ctx = bench.ctx(OWNER, None, &ingress, body.as_bytes());
            let resp = handle_session_limit_resume_route_with_backend(
                &Method::POST,
                bench.session_a.clone(),
                "limit-resume/change",
                &ctx,
                StubBackend {
                    called: Arc::clone(&called),
                    cancel_fn: stub_ok_cancel,
                    change_fn,
                },
            )
            .await
            .expect("handled");
            assert!(called.load(Ordering::SeqCst));
            assert_eq!(resp.status(), expected_status);
            let raw = resp.into_body().collect().await.expect("body").to_bytes();
            let parsed: Value = serde_json::from_slice(&raw).expect("json");
            assert_eq!(parsed["error"]["code"], expected_code);
        }
    }

    #[tokio::test]
    async fn auto_resume_change_rejects_non_owner_stale_expired_and_estop_before_side_effects() {
        let bench = Bench::new();
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let change_path = format!("/api/sessions/{}/limit-resume/change", bench.session_a);
        let (turn_id, rev) = bench.seed_pending_notification(&bench.session_a);
        let settings_path = bench.dir.join("settings.json");

        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        let (status, body) = bench
            .call_json(
                "mobile:standard",
                Some(&std_tok),
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "owner_required");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": "stale-rev"
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "limit_resume_not_pending");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        let expired_at = (Utc::now() - TimeDelta::hours(25)).to_rfc3339();
        bench
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE session_limit_notifications SET notify_at = ?2 \
                     WHERE session_id = ?1 AND failed_turn_id = ?3",
                    af_desk_db::rusqlite::params![&bench.session_a, &expired_at, &turn_id],
                )?;
                Ok(())
            })
            .expect("expire notification");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "limit_resume_not_pending");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        let fresh_at = (Utc::now() + TimeDelta::minutes(10)).to_rfc3339();
        bench
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE session_limit_notifications SET notify_at = ?2, estop_epoch = -1 \
                     WHERE session_id = ?1 AND failed_turn_id = ?3",
                    af_desk_db::rusqlite::params![&bench.session_a, &fresh_at, &turn_id],
                )?;
                Ok(())
            })
            .expect("stale estop epoch");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "estop_active");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        let (_, _, current_epoch) = bench.db.get_estop_state().expect("estop state");
        bench
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE session_limit_notifications SET estop_epoch = ?2 \
                     WHERE session_id = ?1 AND failed_turn_id = ?3",
                    af_desk_db::rusqlite::params![&bench.session_a, current_epoch, &turn_id],
                )?;
                Ok(())
            })
            .expect("restore estop epoch");
        bench.db.set_estop(true).expect("enable estop");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "estop_active");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());
    }

    #[tokio::test]
    async fn auto_resume_change_uses_original_turn_provenance_for_policy_and_project_pause() {
        let bench = Bench::new();
        let change_path = format!("/api/sessions/{}/limit-resume/change", bench.session_a);
        let auto = bench
            .db
            .create_automation(&json!({ "name": "Nightly", "enabled": true }))
            .expect("automation");
        bench
            .db
            .create_automation_run_with_details(AutomationRunSpec {
                automation_id: &auto.id,
                project_id: Some(&bench.project_a),
                triggered_by: "cron",
                status: "running",
                session_id: Some(&bench.session_a),
                skip_reason: None,
                work_key_override: None,
            })
            .expect("automation run");
        let orig_provenance =
            crate::policy_shadow::TurnProvenance::unattended(ElevationGrant::Absent).encode();
        let (turn_id, rev) = bench
            .seed_pending_notification_with_provenance(&bench.session_a, orig_provenance.clone());
        bench
            .db
            .set_project_automation_settings(&bench.project_a, false)
            .expect("pause project automation");

        let settings_path = bench.dir.join("settings.json");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "project_paused");
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());

        bench
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE session_limit_notifications SET provenance = '' \
                     WHERE session_id = ?1 AND failed_turn_id = ?2",
                    af_desk_db::rusqlite::params![&bench.session_a, &turn_id],
                )?;
                Ok(())
            })
            .expect("corrupt provenance");
        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "project_paused");
        assert!(!settings_path.exists());

        bench
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE session_limit_notifications SET provenance = ?2 \
                     WHERE session_id = ?1 AND failed_turn_id = ?3",
                    af_desk_db::rusqlite::params![&bench.session_a, &orig_provenance, &turn_id],
                )?;
                Ok(())
            })
            .expect("restore provenance");
        bench
            .db
            .set_project_automation_settings(&bench.project_a, true)
            .expect("resume project automation");

        let (status, body) = bench
            .call_json(
                OWNER,
                None,
                Method::POST,
                &change_path,
                &json!({
                    "failedTurnId": turn_id,
                    "mode": "auto_resume",
                    "expectedRevision": rev
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limitResume"]["state"], "scheduled");
        let stored_provenance: String = bench
            .db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT provenance FROM session_limit_resumes \
                     WHERE session_id = ?1 AND failed_turn_id = ?2",
                    af_desk_db::rusqlite::params![&bench.session_a, &turn_id],
                    |row| row.get(0),
                )?)
            })
            .expect("stored provenance");
        assert_eq!(stored_provenance, orig_provenance);
        assert!(!settings_path.exists());
        assert!(!bench.allowlist_seed_flag_exists());
    }
}
