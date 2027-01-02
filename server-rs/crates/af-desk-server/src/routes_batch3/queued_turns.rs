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
use crate::batch1_context::db_error_response;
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
    crate::session_runner::check_queued_turn_policy(crate::session_runner::QueuedTurnPolicyCheck {
        db,
        data_dir,
        host_mode,
        provider_update,
        session,
        provider,
        model,
        account_id: account,
        input,
        provenance: send.provenance,
        scope_paused: false,
        project_paused: false,
    })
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
    let mobile = crate::auth::verified_mobile_device_for_ingress(
        ctx.ingress_mode,
        ctx.actor,
        ctx.bearer_token,
        |tok| ctx.b2.verify_cds_token(tok),
    )?;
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
    if let Some(denied) =
        refuse_unless_owner_or_phone(ctx, &sid, message_id, &Method::POST, true).await
    {
        return denied;
    }
    if let Some(denied) = in_flight(ctx, &sid, message_id) {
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
        if db.is_session_or_project_archived(&sid_db)? {
            let code = if session.archived_at.is_some()
                || session.status.eq_ignore_ascii_case("archived")
            {
                if matches!(session.role.as_str(), "orchestrator" | "pm") {
                    "role_session_archived"
                } else {
                    "session_archived"
                }
            } else {
                "project_archived"
            };
            return Err(DbError::Conflict {
                code,
                message: format!("Session {sid_db} or its project is archived"),
            });
        }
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
        let attachments = crate::chat_attachments::rehydrate_saved_attachments_from_body_checked(
            &input,
            &data_dir,
            Some(db),
        )
        .map_err(|err| DbError::Conflict {
            code: err.code,
            message: err.message,
        })?;
        let queued = db.list_queued_messages(&sid_db)?;
        let last_key = crate::policy_shadow::last_turn_provenance_key(&sid_db);
        let last_val = provenance.encode();
        let last_prov = af_desk_db::write_sessions::LastTurnProvenanceWrite {
            key: &last_key,
            value: &last_val,
        };
        let (thread_id, turn_id, prompt, _files) = db
            .put_queued_owner_turn_first_checked_with_provenance(
                &sid_db, &tid_db, is_owner, &last_prov,
            )?;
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
    } else {
        crate::held_queue::approve_archived_leftover_send_now(&sid, &turn_id);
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
    if let Some(denied) = in_flight(ctx, &sid, message_id) {
        return denied;
    }
    if delivery_has(ctx, &sid, turn_id) {
        return already_sent(ctx);
    }
    let sid_db = sid.clone();
    let tid_db = turn_id.to_owned();
    let (messages, can_drain) = match run_db(ctx.db, move |db| {
        super::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_db)?;
        if let Some(replacement) = &text {
            let session = db.get_session(&sid_db)?;
            let selected = db.turn_subscription_model(&sid_db, &tid_db)?;
            let provider = selected
                .as_ref()
                .map_or(session.provider.as_str(), |s| s.provider.as_str());
            let mut input = db.queued_owner_input(&sid_db, &tid_db)?;
            input["text"] = json!(replacement);
            crate::session_runner::check_queued_team_command(&session, provider, &input, "queue")?;
        }
        let (messages, removed_barrier) =
            db.change_queued_owner_turn_checked(&sid_db, &tid_db, text.as_deref(), is_owner)?;
        if text.is_none() {
            crate::policy_shadow::take_queued_turn_provenance_db(db, &sid_db, &tid_db);
        }
        let can_drain = if removed_barrier {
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

pub(super) fn in_flight(
    ctx: &Batch3Context<'_>,
    sid: &str,
    mid: &str,
) -> Option<Response<Full<Bytes>>> {
    ctx.state
        .session
        .in_flight_deliveries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(sid.to_string(), mid.to_string()))
        .then(|| {
            ctx.err(
                StatusCode::CONFLICT,
                "delivery_unsure",
                "Delivery has not settled",
            )
        })
}

struct Flight {
    state: Arc<crate::session_state::SessionRuntimeState>,
    key: (String, String),
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.state
            .in_flight_deliveries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.key);
    }
}

pub(super) async fn deliver(
    ctx: &Batch3Context<'_>,
    sid: &str,
    mid: &str,
    guard: &mut Option<tokio::sync::OwnedMutexGuard<()>>,
) -> Option<Response<Full<Bytes>>> {
    use crate::turn_control_wire::{DeliveryOutcome, DeliveryRequest};
    if let Err(err) = verified_sender_device_for_ctx(ctx) {
        return Some(mobile_verify_error_response(ctx, err));
    }
    if let Some(denied) = refuse_unless_owner_or_phone(ctx, sid, mid, &Method::POST, true).await {
        return Some(denied);
    }
    if let Some(denied) = in_flight(ctx, sid, mid) {
        return Some(denied);
    }
    let state = Arc::clone(&ctx.state.session);
    let target = state
        .active_turns
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(sid)
        .map(|active| active.turn_id.clone());
    let (sid_db, mid_db) = (sid.to_string(), mid.to_string());
    let clicked_by = TurnProvenance::for_actor(ctx.actor);
    let host_mode = ctx.host_state.current_mode();
    let target_db = target.clone();
    let data_dir = ctx.data_dir.to_path_buf();
    let provider_update = Arc::clone(&ctx.state.env.provider_update);
    let inspected = run_db(ctx.db, move |db| {
        let session = db.get_session(&sid_db)?;
        let message = db.delivery_candidate(&sid_db, &mid_db)?;
        let action = if target_db.is_some() {
            "steer"
        } else {
            "queue"
        };
        crate::session_runner::check_queued_team_command(
            &session,
            &session.provider,
            &message.input,
            action,
        )?;
        let denied = |code: &'static str| DbError::Conflict {
            code,
            message: code.to_string(),
        };
        if message.input["attachments"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
            || message
                .input
                .get("materialRef")
                .is_some_and(|v| !v.is_null())
        {
            return Err(denied("deliver_attachments_unsupported"));
        }
        let Some(target) = target_db else {
            if db.has_running_session_turn(&sid_db)? {
                return Err(denied("steer_unsupported"));
            }
            return Ok(message);
        };
        let rights = send_now_rights(db, &sid_db, &mid_db, clicked_by);
        let active = crate::policy_shadow::message_sender_db(db, &sid_db, &target, true);
        if !rights.attended
            || crate::policy_shadow::narrow_turn_provenance(active, rights) != active
            || session.is_af_bound()
            || session.validate_wire_role()? == SessionWireRole::Orchestrator
        {
            return Err(denied("steer_not_allowed"));
        }
        check_send_now(
            db,
            &data_dir,
            host_mode,
            &provider_update,
            &session,
            &message.input,
            &SendNowAs {
                selected: None,
                provenance: rights,
            },
        )?;
        Ok(message)
    })
    .await;
    let message = match inspected {
        Ok(message) => message,
        Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
    };
    let target = target?;
    let channel = state
        .deliveries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(sid.to_string(), target.clone()))
        .cloned();
    let Some(channel) = channel.filter(|tx| !tx.is_closed()) else {
        return Some(ctx.err(
            StatusCode::CONFLICT,
            "steer_unsupported",
            "Running transport does not accept messages",
        ));
    };
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
    let connected = ctx.b2.live_standard_mobile_device_ids();
    let (sid_db, target_db) = (sid.to_string(), target.clone());
    let key = (sid.to_string(), mid.to_string());
    let db = Arc::clone(ctx.db);
    let realtime = Arc::clone(ctx.realtime);
    let data_dir = ctx.data_dir.to_owned();
    let sid_bg = sid.to_string();
    let reserve_guard = guard.take();
    let (started, receipt) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let reservation = run_db(&db, move |db| {
            db.reserve_delivery(&sid_db, &target_db, &message, is_owner, &connected)
        })
        .await?;
        let Some(reservation) = reservation else {
            drop(reserve_guard);
            sync_db_events_and_notify(&db, &realtime).await;
            return Err(DbError::Conflict {
                code: "message_held",
                message: "Sender disconnected".to_string(),
            });
        };
        state
            .in_flight_deliveries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone());
        let flight = Flight {
            state: Arc::clone(&state),
            key,
        };
        let id_bg = reservation.id;
        let (request, reply) = DeliveryRequest::new(id_bg.clone(), reservation.text);
        let deadline = request.deadline;
        drop(channel.try_send(request));
        drop(reserve_guard);
        let _ = started.send((id_bg.clone(), deadline));
        sync_db_events_and_notify(&db, &realtime).await;
        let outcome = reply.await.unwrap_or(DeliveryOutcome::Unsure);
        let lock = state.session_lock(&sid_bg);
        let guard = lock.lock().await;
        let delivered = outcome == DeliveryOutcome::Delivered;
        if outcome != DeliveryOutcome::Unsure {
            let sid_db = sid_bg.clone();
            run_db(&db, move |db| {
                db.finish_delivery(&sid_db, &id_bg, delivered)
            })
            .await?;
        }
        if delivered && let Some(turn_id) = queued_owner_turn_id(&flight.key.1) {
            state.take_queued_turn_wake(&sid_bg, turn_id);
        }
        drop(flight);
        drop(guard);
        sync_db_events_and_notify(&db, &realtime).await;
        if outcome != DeliveryOutcome::Unsure
            && !state
                .active_turns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&sid_bg)
        {
            crate::session_runner::drain_next_queued_turn(
                &db, &state, &realtime, &data_dir, &sid_bg,
            )
            .await;
        }
        Ok::<_, DbError>(outcome)
    });
    let Ok((id, deadline)) = receipt.await else {
        return Some(match task.await {
            Ok(Err(err)) => db_error_response(err, &ctx.as_batch1()),
            _ => ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "delivery_failed",
                "Delivery task stopped",
            ),
        });
    };
    let (status, delivery) = match tokio::time::timeout_at(deadline, task).await {
        Ok(Ok(Ok(DeliveryOutcome::Delivered))) => (StatusCode::OK, "delivered"),
        Ok(Ok(Ok(DeliveryOutcome::NotSent | DeliveryOutcome::Rejected))) => {
            return Some(ctx.err(
                StatusCode::CONFLICT,
                "steer_unsupported",
                "The message was not accepted",
            ));
        }
        Ok(Ok(Err(err))) => return Some(db_error_response(err, &ctx.as_batch1())),
        _ => (StatusCode::ACCEPTED, "unsure"),
    };
    Some(json_response_opts(
        status,
        &json!({"ok":true,"status":delivery,"deliveryState":delivery,
        "sessionId":sid,"messageId":mid,"turnId":target,"deliveryId":id}),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}
