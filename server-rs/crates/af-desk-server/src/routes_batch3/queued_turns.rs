use std::path::Path;
use std::sync::Arc;

use af_desk_db::held_queue::{
    OWNER_REQUIRED_BEHIND_HELD_MESSAGE, OWNER_REQUIRED_EDIT_MESSAGE, OWNER_REQUIRED_HELD_MESSAGE,
    QueuedTurnPosition,
};
use af_desk_db::models::SessionWireRole;
use af_desk_db::write_sessions::{ChatTurnModel, queued_owner_turn_id};
use af_desk_db::{DbError, DeskDb, SessionRecord};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use super::Batch3Context;
use super::sessions_inbox_orch::{agy_ro_conflict_err, session_violates_agy_read_only};
use crate::batch1_context::db_error_response;
use crate::chat_attachments::rehydrate_saved_attachments;
use crate::config::HostMode;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::orchestration::role_wake::authorize_session_turn_with_host_mode;
use crate::policy_shadow::TurnProvenance;
use crate::provider_update::ProviderUpdateManager;
use crate::routes_wave0::json_response_opts;
use crate::session_runner::{SpawnTurnParams, cancel_active_turn};

pub(super) struct SendNowAs<'a> {
    pub(super) selected: Option<&'a ChatTurnModel>,
    pub(super) provenance: TurnProvenance,
}

pub(super) fn check_send_now(
    db: &DeskDb,
    data_dir: &Path,
    host_mode: HostMode,
    provider_update: &ProviderUpdateManager,
    session: &SessionRecord,
    input: &Value,
    send: &SendNowAs<'_>,
) -> Result<(), DbError> {
    let current_account = session.account_id.as_deref();
    let (provider, model, account) = match send.selected {
        Some(selected) => (
            selected.provider.as_str(),
            Some(selected.model.as_str()),
            selected.account_after(&session.provider, current_account),
        ),
        None => (
            session.provider.as_str(),
            session.model.as_deref(),
            current_account,
        ),
    };
    let settings = af_desk_db::read_settings_json(data_dir);
    let raw = crate::session_runner::resolve_raw_session_autonomy_on_db(db, &settings, session);
    let autonomy = crate::policy_shadow::build_session_autonomy_input(
        db,
        &settings,
        session,
        &raw,
        model,
        Some(send.provenance),
    );
    let write_targets =
        crate::policy_shadow::resolve_session_write_targets_on_db(db, session, &autonomy);
    crate::policy_shadow::enforce_provider_policy_for_parent(
        crate::policy_shadow::ProviderPolicyParams {
            db,
            data_dir,
            host_mode,
            scope_paused: false,
            project_paused: false,
            requested_provider: provider,
            requested_model: model,
            requested_account: crate::policy_shadow::precheck_account(db, provider, account),
            account_ready: true,
            backup_accounts: Vec::new(),
            write_targets,
            autonomy,
        },
        crate::policy_shadow::claimed_parent_differs(
            input.get("parentSessionId").and_then(Value::as_str),
            session.parent_session_id.as_deref(),
        ),
    )
    .map_err(crate::policy_shadow::stop_deny_db_error)?;
    if !session.is_af_bound() && provider_update.is_provider_id_updating(provider) {
        return Err(crate::provider_update::provider_update_in_progress_db_error());
    }
    if session_violates_agy_read_only(db, data_dir, session, Some(provider)) {
        return Err(agy_ro_conflict_err());
    }
    Ok(())
}

pub(super) fn send_now_rights(
    db: &DeskDb,
    sid: &str,
    message_id: &str,
    clicked_by: TurnProvenance,
) -> TurnProvenance {
    let kept_under = queued_owner_turn_id(message_id).unwrap_or(message_id);
    let sent_by = crate::policy_shadow::waiting_message_sender_db(db, sid, kept_under)
        .unwrap_or_else(TurnProvenance::narrowest);
    crate::policy_shadow::narrow_turn_provenance(sent_by, clicked_by)
}

pub(super) fn verified_sender_device_for_ctx(
    ctx: &Batch3Context<'_>,
) -> Result<
    Option<af_desk_db::held_queue::VerifiedSenderDevice>,
    crate::auth::MobileDeviceVerifyError,
> {
    let mobile =
        crate::auth::verified_mobile_device_for_caller(ctx.actor, ctx.bearer_token, |tok| {
            ctx.b2.verify_cds_token(tok)
        })?;
    Ok(crate::policy_shadow::verified_sender_device(
        mobile.as_ref(),
    ))
}

pub(super) fn mobile_verify_error_response(
    ctx: &Batch3Context<'_>,
    err: crate::auth::MobileDeviceVerifyError,
) -> Response<Full<Bytes>> {
    match err {
        crate::auth::MobileDeviceVerifyError::Unauthorized => ctx.err(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "모바일 기기 인증 정보를 다시 확인해 주세요.",
        ),
        crate::auth::MobileDeviceVerifyError::InvalidScope => ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "모바일 기기 권한을 다시 확인해 주세요.",
        ),
    }
}

pub(super) async fn refuse_unless_owner_or_phone_queued_message(
    ctx: &Batch3Context<'_>,
    sid: &str,
    message_id: &str,
    is_patch: bool,
) -> Option<Response<Full<Bytes>>> {
    if crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return None;
    }
    if ctx.actor == crate::http_primitives::SCOPE_MOBILE_READONLY {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "이 작업은 읽기 전용 휴대폰에서 할 수 없어요.",
        ));
    }
    let (sid_db, mid_db) = (sid.to_string(), message_id.to_string());
    let held = match run_db(ctx.db, move |db| {
        db.is_queued_message_held(&sid_db, &mid_db)
    })
    .await
    {
        Ok(held) => held,
        Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
    };
    if !held {
        return None;
    }
    let msg = if is_patch {
        OWNER_REQUIRED_EDIT_MESSAGE
    } else {
        OWNER_REQUIRED_HELD_MESSAGE
    };
    if ctx.actor != crate::http_primitives::SCOPE_MOBILE_STANDARD {
        return Some(ctx.err(StatusCode::FORBIDDEN, "owner_required", msg));
    }
    let scope = match crate::routes_batch3::recall_scope_for_request(ctx) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    let unseen = format!("No such session {sid}");
    let sid_scope = sid.to_string();
    let allowed = match run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_scope)?;
        Ok(match session.project_id {
            Some(project) => scope.project_filter(db)?(&project),
            None => scope.allows_projectless(),
        })
    })
    .await
    {
        Ok(allowed) => allowed,
        Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
    };
    if !allowed {
        return Some(ctx.err(StatusCode::NOT_FOUND, "session_not_found", &unseen));
    }
    Some(ctx.err(StatusCode::FORBIDDEN, "owner_required", msg))
}

pub(super) async fn refuse_unless_owner_or_phone(
    ctx: &Batch3Context<'_>,
    sid: &str,
    message_id: &str,
    method: &Method,
    is_send_now: bool,
) -> Option<Response<Full<Bytes>>> {
    if crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return None;
    }
    if ctx.actor == crate::http_primitives::SCOPE_MOBILE_READONLY {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "이 작업은 읽기 전용 휴대폰에서 할 수 없어요.",
        ));
    }
    let owner_required = |msg: &str| Some(ctx.err(StatusCode::FORBIDDEN, "owner_required", msg));
    if ctx.actor != crate::http_primitives::SCOPE_MOBILE_STANDARD {
        return owner_required("Only the owner can change this queued message");
    }
    let scope = match crate::routes_batch3::recall_scope_for_request(ctx) {
        Ok(scope) => scope,
        Err(err) => return Some(err.into_response(ctx.csp_host, ctx.skip_csp)),
    };
    let unseen = format!("No such session {sid}");
    let (sid, message_id) = (sid.to_string(), message_id.to_string());
    let checked = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid)?;
        let conversation = session.validate_wire_role()? != SessionWireRole::Orchestrator
            && !session.is_af_bound();
        let restricted = matches!(
            scope,
            crate::approved_recall::RecallProjectScope::Projects(_)
        );
        let owners_only = restricted && session.project_id.is_none();
        let allowed = match session.project_id {
            Some(project) => scope.project_filter(db)?(&project),
            None => scope.allows_projectless(),
        };
        let turn_id = queued_owner_turn_id(&message_id);
        if let Some(turn_id) = turn_id {
            let pos = db.queued_turn_position(&sid, turn_id)?;
            if pos == QueuedTurnPosition::Held {
                return Ok((allowed, false, OWNER_REQUIRED_HELD_MESSAGE));
            }
            if is_send_now && pos == QueuedTurnPosition::BehindHeld {
                return Ok((allowed, false, OWNER_REQUIRED_BEHIND_HELD_MESSAGE));
            }
        } else {
            let pos = db.queued_message_position(&sid, &message_id)?;
            if pos == QueuedTurnPosition::Held {
                return Ok((allowed, false, OWNER_REQUIRED_HELD_MESSAGE));
            }
            if is_send_now && pos == QueuedTurnPosition::BehindHeld {
                return Ok((allowed, false, OWNER_REQUIRED_BEHIND_HELD_MESSAGE));
            }
        }
        let kept_under = turn_id.unwrap_or(&message_id);
        let from_a_person = crate::policy_shadow::waiting_message_sender_db(db, &sid, kept_under)
            .is_some_and(|sender| sender.attended);
        let waits = match turn_id {
            Some(turn_id) => db.is_session_turn_queued(&sid, turn_id)?,
            None => db
                .list_queued_messages(&sid)?
                .iter()
                .any(|message| message.id == message_id),
        };
        let may_change = conversation && !owners_only && (from_a_person || !waits);
        Ok((
            allowed,
            may_change,
            "Only the owner can change this queued message",
        ))
    })
    .await;
    match checked {
        Ok((true, true, _)) if *method == Method::PATCH => Some(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            OWNER_REQUIRED_EDIT_MESSAGE,
        )),
        Ok((true, true, _)) => None,
        Ok((true, false, msg)) => owner_required(msg),
        Ok((false, _, _)) => Some(ctx.err(StatusCode::NOT_FOUND, "session_not_found", &unseen)),
        Err(err) => Some(db_error_response(err, &ctx.as_batch1())),
    }
}

fn delivery_has(ctx: &Batch3Context<'_>, sid: &str, turn_id: &str) -> bool {
    ctx.state
        .session
        .active_turns
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(sid)
        .is_some_and(|active| active.turn_id == turn_id)
}

fn already_sent(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    ctx.err(
        StatusCode::CONFLICT,
        "already_sent",
        "Delivery has taken this message",
    )
}

pub(super) async fn send_now(
    ctx: &Batch3Context<'_>,
    sid: String,
    message_id: &str,
    turn_id: &str,
) -> Response<Full<Bytes>> {
    let lock = ctx.state.session_lock(&sid);
    let _guard = lock.lock().await;
    if let Some(denied) =
        refuse_unless_owner_or_phone(ctx, &sid, message_id, &Method::POST, true).await
    {
        return denied;
    }
    if delivery_has(ctx, &sid, turn_id) {
        return already_sent(ctx);
    }
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
    crate::session_cli_process::refresh_unverified_for_session(ctx.db, &sid).await;
    let (sid_db, tid_db, mid_db) = (sid.clone(), turn_id.to_string(), message_id.to_string());
    let data_dir = ctx.data_dir.to_path_buf();
    let host_mode = ctx.host_state.current_mode();
    let clicked_by = TurnProvenance::for_actor(ctx.actor);
    let provider_update = Arc::clone(&ctx.state.env.provider_update);
    let taken = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_db)?;
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_db)?;
        let input = db.queued_owner_input(&sid_db, &tid_db)?;
        let selected = db.turn_subscription_model(&sid_db, &tid_db)?;
        let provenance = send_now_rights(db, &sid_db, &mid_db, clicked_by);
        check_send_now(
            db,
            &data_dir,
            host_mode,
            &provider_update,
            &session,
            &input,
            &SendNowAs {
                selected: selected.as_ref(),
                provenance,
            },
        )?;
        authorize_session_turn_with_host_mode(
            db,
            host_mode,
            &session.role,
            session.project_id.as_deref(),
        )?;
        let queued = db.list_queued_messages(&sid_db)?;
        let (thread_id, turn_id, prompt, files) =
            db.put_queued_owner_turn_first_checked(&sid_db, &tid_db, is_owner)?;
        crate::policy_shadow::record_last_turn_provenance_db(db, &sid_db, provenance)?;
        let attachments = rehydrate_saved_attachments(&files, &data_dir, Some(db));
        let (sent, waiting): (Vec<_>, Vec<_>) =
            queued.into_iter().partition(|message| message.id == mid_db);
        let params = (session, thread_id, turn_id, prompt, attachments, provenance);
        Ok((params, sent.into_iter().next(), waiting))
    })
    .await;
    let ((session, thread_id, turn_id, prompt, attachments, provenance), sent, waiting) =
        match taken {
            Ok(taken) => taken,
            Err(DbError::Conflict { code, .. })
                if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
            {
                return crate::providers::agy_read_only_unavailable_response(
                    Some(ctx.data_dir),
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            Err(err) => return db_error_response(err, &ctx.as_batch1()),
        };
    let sent_json = sent
        .as_ref()
        .map(|message| crate::held_queue::shape_queued_message_json(message, is_owner));
    let waiting_json = crate::held_queue::shape_queued_messages_json(&waiting, is_owner);
    let answer = json!({
        "ok": true,
        "status": "steered",
        "sent": sent_json,
        "messages": waiting_json,
        "turn": {
            "ok": true,
            "sessionId": sid,
            "threadId": thread_id,
            "turnId": turn_id,
            "status": "running",
        },
    });
    if is_owner {
        crate::held_queue::approve_owner_send_now(&sid, &turn_id);
    }
    cancel_active_turn(&ctx.state.session, &sid);
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    crate::session_runner::spawn_session_turn_with_provenance(
        SpawnTurnParams {
            db: Arc::clone(ctx.db),
            state: Arc::clone(&ctx.state.session),
            realtime: Arc::clone(ctx.realtime),
            data_dir: ctx.data_dir.to_path_buf(),
            session,
            thread_id,
            turn_id,
            prompt,
            attachments,
            is_queued_recovery: true,
            turn_wake: None,
        },
        provenance,
    );
    json_response_opts(StatusCode::OK, &answer, ctx.csp_host, ctx.skip_csp)
}

pub(super) async fn change(
    ctx: &Batch3Context<'_>,
    sid: String,
    message_id: &str,
    turn_id: &str,
    method: &Method,
) -> Response<Full<Bytes>> {
    let lock = ctx.state.session_lock(&sid);
    let _guard = lock.lock().await;
    if let Some(denied) = refuse_unless_owner_or_phone(ctx, &sid, message_id, method, false).await {
        return denied;
    }
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
    if *method == Method::PATCH && !is_owner {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            OWNER_REQUIRED_EDIT_MESSAGE,
        );
    }
    let text = if *method == Method::PATCH {
        let body = match ctx.parse_json() {
            Ok(value) => value,
            Err(response) => return *response,
        };
        let Some(text) = body
            .as_object()
            .filter(|obj| obj.len() == 1)
            .and_then(|obj| obj.get("text"))
            .and_then(Value::as_str)
        else {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_message",
                "Only text can be edited",
            );
        };
        Some(text.to_owned())
    } else {
        None
    };
    if delivery_has(ctx, &sid, turn_id) {
        return already_sent(ctx);
    }
    let sid_db = sid.clone();
    let tid_db = turn_id.to_owned();
    let (messages, can_drain) = match run_db(ctx.db, move |db| {
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_db)?;
        let (messages, deleted_was_held) =
            db.change_queued_owner_turn_checked(&sid_db, &tid_db, text.as_deref(), is_owner)?;
        if text.is_none() {
            crate::policy_shadow::take_queued_turn_provenance_db(db, &sid_db, &tid_db);
        }
        let can_drain = if deleted_was_held {
            let session = db.get_session(&sid_db)?;
            session.archived_at.is_none()
                && !session.status.eq_ignore_ascii_case("archived")
                && session.status != "stopped"
        } else {
            false
        };
        Ok((messages, can_drain))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return db_error_response(err, &ctx.as_batch1()),
    };
    let messages_json = crate::held_queue::shape_queued_messages_json(&messages, is_owner);
    let mut result = if *method == Method::DELETE {
        crate::held_queue::clear_owner_send_now(&sid, turn_id);
        ctx.state.take_queued_turn_wake(&sid, turn_id);
        json!({"ok":true})
    } else {
        let Some(edited) = messages.iter().find(|m| m.id == message_id) else {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "Edited message missing from queue",
            );
        };
        let mut edited = crate::held_queue::shape_queued_message_json(edited, is_owner);
        edited["from"] = json!("user");
        edited
    };
    result["messages"] = json!(messages_json);
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    if *method == Method::DELETE && can_drain {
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
    json_response_opts(StatusCode::OK, &result, ctx.csp_host, ctx.skip_csp)
}
