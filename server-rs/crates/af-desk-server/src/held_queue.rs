use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::held_queue::{PreStartTurnOutcome, is_held_inbox_id};
use af_desk_db::team_budget::{TEAM_BUDGET_SPENT, TEAM_BUDGET_SPENT_MESSAGE, TEAM_SLOT_FULL};
use af_desk_db::turn_results::TurnNoticeInput;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb, QueuedMessageRecord};
use serde_json::{Value, json};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::policy_shadow::{StopEnforceError, TurnProvenance};
use crate::session_state::SessionRuntimeState;
use crate::turn_wake::TurnWake;

const WAITING_FOR_TEAMS_MESSAGE: &str =
    "다른 팀이 일하고 있어 기다리고 있어요. 자리가 나면 자동으로 이어 해요.";

pub(crate) enum PreStartStartResult {
    Ready,
    StopNoDrain,
    WaitForTeamSlot,
    FallthroughDrain,
}

pub fn shape_queued_message_json(msg: &QueuedMessageRecord, is_owner: bool) -> Value {
    let mut value = serde_json::to_value(msg).unwrap_or(Value::Null);
    if let Value::Object(ref mut obj) = value {
        for key in [
            "deviceName",
            "deviceId",
            "senderDeviceId",
            "device_name",
            "device_id",
            "sender_device_id",
        ] {
            obj.remove(key);
        }
        if msg.state.as_deref() == Some("held") {
            obj.insert("state".to_string(), Value::String("held".to_string()));
            obj.insert(
                "heldReason".to_string(),
                Value::String(
                    msg.held_reason
                        .clone()
                        .unwrap_or_else(|| "phone_access_changed".to_string()),
                ),
            );
            if is_owner {
                obj.insert(
                    "deviceName".to_string(),
                    msg.device_name
                        .as_deref()
                        .map(|name| Value::String(name.to_string()))
                        .unwrap_or(Value::Null),
                );
            }
        } else {
            if msg.state.as_deref() != Some("unsure") {
                obj.remove("state");
            }
            obj.remove("heldReason");
            obj.remove("held_reason");
        }
    }
    value
}

pub fn shape_queued_messages_json(msgs: &[QueuedMessageRecord], is_owner: bool) -> Vec<Value> {
    msgs.iter()
        .map(|msg| shape_queued_message_json(msg, is_owner))
        .collect()
}

fn approved_owner_send_now() -> &'static Mutex<HashSet<(String, String)>> {
    static SET: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn approve_owner_send_now(session_id: &str, turn_id: &str) {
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

pub fn clear_owner_send_now(session_id: &str, turn_id: &str) {
    let mut guard = approved_owner_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&(session_id.to_string(), turn_id.to_string()));
    drop(guard);
    clear_archived_leftover_send_now(session_id, turn_id);
}

fn approved_archived_leftover_send_now() -> &'static Mutex<HashSet<(String, String)>> {
    static SET: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn approve_archived_leftover_send_now(session_id: &str, turn_id: &str) {
    let mut guard = approved_archived_leftover_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert((session_id.to_string(), turn_id.to_string()));
}

fn take_archived_leftover_send_now(session_id: &str, turn_id: &str) -> bool {
    let mut guard = approved_archived_leftover_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&(session_id.to_string(), turn_id.to_string()))
}

fn clear_archived_leftover_send_now(session_id: &str, turn_id: &str) {
    let mut guard = approved_archived_leftover_send_now()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&(session_id.to_string(), turn_id.to_string()));
}

pub(crate) fn connected_standard_mobile_device_ids(state: &SessionRuntimeState) -> HashSet<String> {
    state
        .bot
        .room_devices
        .upgrade()
        .map(|b2| b2.live_standard_mobile_device_ids())
        .unwrap_or_default()
}

fn flush_expired_mobile_devices_from_state(
    db: &DeskDb,
    state: &SessionRuntimeState,
) -> Result<bool, DbError> {
    let Some(b2) = state.bot.room_devices.upgrade() else {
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
    state: &Arc<SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
) -> Result<(), DbError> {
    let state_exp = Arc::clone(state);
    let changed = run_db(db, move |d| {
        flush_expired_mobile_devices_from_state(d, &state_exp)
    })
    .await?;
    if changed {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(())
}

pub(crate) async fn start_queued_turn_or_hold(
    db: &Arc<DeskDb>,
    state: &Arc<SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    (sid, tid, trid): (String, String, String),
    prompt: String,
    provenance: TurnProvenance,
) -> PreStartStartResult {
    let allow_held = take_owner_send_now(&sid, &trid);
    let allow_archived_leftover = take_archived_leftover_send_now(&sid, &trid) || allow_held;
    let sid_wake = sid.clone();
    let trid_wake = trid.clone();
    let sid_log = sid.clone();
    let trid_log = trid.clone();
    let state_check = Arc::clone(state);
    let cached_discovery = state_check
        .env
        .model_discovery
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    let start_res = run_db(db, move |d| {
        let expired_changed = flush_expired_mobile_devices_from_state(d, &state_check)?;
        let connected = connected_standard_mobile_device_ids(&state_check);
        let calls = crate::session_runner::calls_a_bot(d, &json!({ "text": &prompt }))?;
        let queued_key = crate::policy_shadow::queued_turn_provenance_key(&sid, &trid);
        let last_key = crate::policy_shadow::last_turn_provenance_key(&sid);
        let resolve_last = |raw: Option<&str>| {
            raw.and_then(crate::policy_shadow::TurnProvenance::decode)
                .map_or(provenance, |stored| {
                    crate::policy_shadow::narrow_turn_provenance(stored, provenance)
                })
                .encode()
        };
        let prov_move = af_desk_db::write_sessions::QueuedTurnProvenanceMove {
            queued_key: &queued_key,
            last_key: &last_key,
            resolve_last: &resolve_last,
        };
        let fallback_discovery;
        let discovery = match cached_discovery.as_deref() {
            Some(cache) => cache,
            None => {
                fallback_discovery =
                    crate::model_discovery::ModelDiscoveryCache::new_with_isolation(
                        d.data_dir(),
                        None,
                        None,
                        true,
                    );
                &fallback_discovery
            }
        };
        let is_tier_supported = |provider: &str, model: Option<&str>, tier: &str| {
            crate::session_runner::validate_provider_service_tier_patch(
                discovery,
                provider,
                model,
                Some(&Value::String(tier.to_string())),
            )
            .is_ok()
        };
        let (outcome, changed) = d.start_queued_session_turn_checked_with_tier_validator(
            (&sid, &tid, &trid),
            calls,
            &connected,
            (allow_held, allow_archived_leftover),
            Some(&prov_move),
            Some(&is_tier_supported),
        )?;
        if outcome == PreStartTurnOutcome::NotQueued {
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
        Ok((PreStartTurnOutcome::WaitsForTeamSlot, _)) => {
            tell_waiting_for_team_slot(db, realtime, &sid_wake, &trid_wake).await;
            PreStartStartResult::WaitForTeamSlot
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
    state: &SessionRuntimeState,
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

pub fn remove_queued_turn_wakes(
    state: &SessionRuntimeState,
    session_id: &str,
    turn_ids: &[String],
) {
    for turn_id in turn_ids {
        state.take_queued_turn_wake(session_id, turn_id);
    }
}

pub fn clear_provenance_for_turn_ids(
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
    state: &SessionRuntimeState,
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
    state: &Arc<SessionRuntimeState>,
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
            crate::session_runner::turn_db_failed();
            eprintln!("held_queue: interrupt preserving held failed for {session_id}: {err}");
        }
    }
    sync_db_events_and_notify(db, realtime).await;
}

pub(crate) async fn interrupt_for_policy(
    db: &Arc<DeskDb>,
    state: &Arc<SessionRuntimeState>,
    realtime: &Arc<Batch4State>,
    (session_id, turn_id): (&str, &str),
    reason: &StopEnforceError,
) {
    if !matches!(reason, StopEnforceError::TeamBudgetSpent) {
        let why = json!({
            "reason": reason.code("internal_error"),
            "message": reason.message(),
        });
        return interrupt_preserving_held(db, state, realtime, session_id, why).await;
    }
    let sid = session_id.to_string();
    let why = json!({
        "reason": TEAM_BUDGET_SPENT,
        "message": TEAM_BUDGET_SPENT_MESSAGE,
        "turnId": turn_id,
    });
    let stopped = run_db(db, move |d| {
        d.append_session_turn_message(&sid, "interrupt", &why, TurnOrigin::Host)
    })
    .await;
    if let Err(err) = stopped {
        crate::session_runner::turn_db_failed();
        eprintln!("held_queue: stopping the spent team failed for {session_id}: {err}");
    }
    sync_db_events_and_notify(db, realtime).await;
}

pub async fn tell_waiting_for_team_slot(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    turn_id: &str,
) {
    let (sid, tid) = (session_id.to_string(), turn_id.to_string());
    let recorded = run_db(db, move |d| {
        d.record_turn_notice(&TurnNoticeInput {
            session_id: &sid,
            turn_id: &tid,
            thread_id: None,
            level: "info",
            code: TEAM_SLOT_FULL,
            message: WAITING_FOR_TEAMS_MESSAGE,
            data: None,
        })
    })
    .await;
    match recorded {
        Ok(notice) if !notice.inserted => {}
        Ok(_) => sync_db_events_and_notify(db, realtime).await,
        Err(err) => {
            eprintln!("team slot notice failed for {session_id}:{turn_id}: {err}");
        }
    }
}

pub fn split_held_inbox_ids(ids: Vec<String>) -> (Vec<String>, Vec<String>) {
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
