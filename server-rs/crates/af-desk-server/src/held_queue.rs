use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::held_queue::{PreStartTurnOutcome, VerifiedSenderDevice, is_held_inbox_id};
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::features::read_api::registry::Registry;
use crate::orchestration::role_wake::TurnWake;
use crate::policy_shadow::TurnProvenance;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::{Batch3Context, Batch3State};

pub(crate) enum PreStartStartResult {
    Ready,
    StopNoDrain,
    FallthroughDrain,
}

fn approved_owner_send_now() -> &'static Mutex<HashSet<(String, String)>> {
    static SET: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn approve_owner_send_now(session_id: &str, turn_id: &str) {
    let mut guard = approved_owner_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert((session_id.to_string(), turn_id.to_string()));
}

fn take_owner_send_now(session_id: &str, turn_id: &str) -> bool {
    let mut guard = approved_owner_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&(session_id.to_string(), turn_id.to_string()))
}

pub(crate) fn clear_owner_send_now(session_id: &str, turn_id: &str) {
    let mut guard = approved_owner_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&(session_id.to_string(), turn_id.to_string()));
}

fn connected_standard_mobile_device_ids(state: &Batch3State) -> HashSet<String> {
    state
        .room_devices
        .upgrade()
        .map(|b2| b2.live_standard_mobile_device_ids())
        .unwrap_or_default()
}

fn flush_expired_mobile_devices_from_batch3(
    db: &DeskDb,
    state: &Batch3State,
) -> Result<bool, DbError> {
    let Some(b2) = state.room_devices.upgrade() else {
        return Ok(false);
    };
    let expired = b2.sweep_expired_mobile_device_ids();
    if expired.is_empty() {
        return Ok(false);
    }
    match db.disconnect_mobile_devices_and_hold(&expired) {
        Ok(changed) => Ok(changed),
        Err(err) => {
            b2.record_expired_mobile_device_ids(expired);
            Err(err)
        }
    }
}

pub(crate) async fn flush_expired_before_drain(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
) -> bool {
    let state_exp = Arc::clone(state);
    match run_db(db, move |d| {
        flush_expired_mobile_devices_from_batch3(d, &state_exp)
    })
    .await
    {
        Ok(changed) => {
            if changed {
                sync_db_events_and_notify(db, realtime).await;
            }
            true
        }
        Err(err) => {
            eprintln!("held_queue: expired mobile device hold failed before drain: {err}");
            false
        }
    }
}

pub(crate) async fn start_queued_turn_or_hold(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    sid: String,
    tid: String,
    trid: String,
    prompt: String,
) -> PreStartStartResult {
    let allow_held = take_owner_send_now(&sid, &trid);
    let sid_wake = sid.clone();
    let trid_wake = trid.clone();
    let sid_log = sid.clone();
    let trid_log = trid.clone();
    let state_check = Arc::clone(state);
    let start_res = run_db(db, move |d| {
        let expired_changed = flush_expired_mobile_devices_from_batch3(d, &state_check)?;
        let connected = connected_standard_mobile_device_ids(&state_check);
        let calls = crate::session_runner::calls_a_bot(d, &json!({ "text": &prompt }))?;
        let (outcome, changed) = d.start_queued_session_turn_checked(
            &sid, &tid, &trid, calls, &connected, allow_held,
        )?;
        if outcome == PreStartTurnOutcome::Ready {
            crate::policy_shadow::take_queued_turn_provenance_db(d, &sid, &trid);
        }
        Ok((outcome, changed || expired_changed))
    })
    .await;
    match start_res {
        Ok((PreStartTurnOutcome::Ready, _)) => {
            state.take_queued_turn_wake(&sid_wake, &trid_wake);
            PreStartStartResult::Ready
        }
        Ok((PreStartTurnOutcome::Held | PreStartTurnOutcome::BlockedByHeld, changed)) => {
            if changed {
                sync_db_events_and_notify(db, realtime).await;
            }
            PreStartStartResult::StopNoDrain
        }
        Ok((PreStartTurnOutcome::NotQueued, changed)) => {
            if changed {
                sync_db_events_and_notify(db, realtime).await;
            }
            PreStartStartResult::FallthroughDrain
        }
        Err(err) => {
            eprintln!("held_queue: pre-start check failed for {sid_log}:{trid_log}: {err}");
            PreStartStartResult::StopNoDrain
        }
    }
}

pub(crate) fn park_queued_turn(
    db: &DeskDb,
    state: &Batch3State,
    session_id: &str,
    turn_id: &str,
    provenance: TurnProvenance,
    wake: Option<TurnWake>,
) {
    if let Err(err) =
        crate::policy_shadow::park_queued_turn_provenance_db(db, session_id, turn_id, provenance)
    {
        eprintln!("Failed to park queued turn provenance for {session_id}:{turn_id}: {err}");
    }
    if let Some(wake) = wake {
        state.park_queued_turn_wake(session_id, turn_id.to_string(), wake);
    }
}

pub(crate) fn remove_queued_turn_wakes(
    state: &Batch3State,
    session_id: &str,
    turn_ids: &[String],
) {
    for turn_id in turn_ids {
        state.take_queued_turn_wake(session_id, turn_id);
    }
}

pub(crate) fn clear_provenance_for_turn_ids(
    db: &DeskDb,
    session_id: &str,
    turn_ids: &[String],
) -> Result<(), DbError> {
    let prefix = format!("queued_turn_prov:{session_id}:");
    for turn_id in turn_ids {
        let key = format!("{prefix}{turn_id}");
        db.delete_policy_flag(&key)?;
    }
    Ok(())
}

pub(crate) fn clear_non_held_provenance_and_wakes(
    db: &DeskDb,
    state: &Batch3State,
    session_id: &str,
) {
    let non_held_ids = match db.list_non_held_queued_turn_ids(session_id) {
        Ok(ids) => ids,
        Err(err) => {
            eprintln!("held_queue: failed to list non-held queued turns for {session_id}: {err}");
            return;
        }
    };
    if let Err(err) = db.clear_non_held_queued_turn_provenance(session_id) {
        eprintln!("held_queue: failed to clear non-held provenance for {session_id}: {err}");
        return;
    }
    remove_queued_turn_wakes(state, session_id, &non_held_ids);
}

pub(crate) async fn interrupt_preserving_held(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    payload: Value,
) {
    let sid = session_id.to_string();
    let res = run_db(db, move |d| {
        let non_held_ids = d.list_non_held_queued_turn_ids(&sid)?;
        d.clear_non_held_queued_turn_provenance(&sid)?;
        d.append_session_turn_message(&sid, "interrupt", &payload, TurnOrigin::Host)?;
        Ok(non_held_ids)
    })
    .await;
    match res {
        Ok(non_held_ids) => remove_queued_turn_wakes(state, session_id, &non_held_ids),
        Err(err) => {
            eprintln!("held_queue: interrupt preserving held failed for {session_id}: {err}");
        }
    }
    sync_db_events_and_notify(db, realtime).await;
}

pub(crate) fn split_held_inbox_ids(ids: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut kept = Vec::new();
    let mut held = Vec::new();
    for id in ids {
        if is_held_inbox_id(&id) {
            held.push(id);
        } else {
            kept.push(id);
        }
    }
    (kept, held)
}

pub(crate) fn verified_sender_device_for_ctx(
    ctx: &Batch3Context<'_>,
) -> Option<VerifiedSenderDevice> {
    let mobile =
        crate::auth::verified_mobile_device_for_caller(ctx.actor, ctx.bearer_token, |tok| {
            ctx.b2.verify_cds_token(tok)
        });
    crate::policy_shadow::verified_sender_device(mobile.as_ref())
}

pub(crate) async fn block_project_removal_if_held(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let target = if *method == Method::DELETE {
        path.strip_prefix("/api/projects/")
            .filter(|id| !id.is_empty() && !id.contains('/'))
            .map(ToString::to_string)?
    } else if *method == Method::POST && path == "/api/af/project-remove" {
        let body = ctx.parse_json_or_empty().ok()?;
        body.get("id")
            .or_else(|| body.get("project"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)?
    } else {
        return None;
    };
    let check = run_db(ctx.db, move |db| {
        let Some(project_id) = Registry::removal_id(db, target)? else {
            return Ok(());
        };
        db.ensure_project_archivable_no_held(&project_id)
    })
    .await;
    match check {
        Ok(()) => None,
        Err(err) => Some(db_error_response(err, &ctx.as_batch1())),
    }
}

pub(crate) async fn refuse_unless_owner_or_phone_queued_message(
    ctx: &Batch3Context<'_>,
    sid: &str,
    message_id: &str,
    is_patch: bool,
) -> Option<Response<Full<Bytes>>> {
    if crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return None;
    }
    if ctx.actor == crate::routes_batch2::SCOPE_MOBILE_READONLY {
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
        af_desk_db::held_queue::OWNER_REQUIRED_EDIT_MESSAGE
    } else {
        af_desk_db::held_queue::OWNER_REQUIRED_HELD_MESSAGE
    };
    if ctx.actor != crate::routes_batch2::SCOPE_MOBILE_STANDARD {
        return Some(ctx.err(StatusCode::FORBIDDEN, "owner_required", msg));
    }
    let scope = match crate::approved_recall::recall_scope_for_request(ctx) {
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
