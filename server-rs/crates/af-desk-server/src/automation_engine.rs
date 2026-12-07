#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write::{AutomationRunSpec, now_millis};
use af_desk_db::write_sessions::TurnEffortPatch;
use af_desk_db::{AutomationRecord, AutomationRunRecord, DbError, DeskDb};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::power_gate::PowerGate;
use crate::routes_batch3::Batch3State;
use crate::schedule::{ParsedCron, resolve_timezone_offset};
use crate::session_runner::{SpawnTurnParams, cancel_active_turn, spawn_session_turn};

const AUTOMATION_SCHEDULER_TICK_SECS: u64 = 15;
const RUN_WATCHER_TIMEOUT_SECS: u64 = 600;
const MAX_IMPORT_ITEMS: usize = 200;

#[derive(Clone)]
pub struct AutomationRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct AutomationSchedulerState {
    pub last_checked_ms: i64,
}

impl AutomationSchedulerState {
    pub fn new(now_ms: i64) -> Self {
        Self {
            last_checked_ms: now_ms,
        }
    }
}

pub enum AutomationExecuteError {
    Paused,
    Db(DbError),
}

impl From<DbError> for AutomationExecuteError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

pub fn extract_import_items(payload: &Value) -> Result<Vec<Value>, String> {
    let items: Vec<Value> = if let Some(arr) = payload.as_array() {
        arr.clone()
    } else if let Some(arr) = payload.get("automations").and_then(Value::as_array) {
        arr.clone()
    } else if payload
        .as_object()
        .is_some_and(|obj| obj.get("name").and_then(Value::as_str).is_some())
    {
        vec![payload.clone()]
    } else {
        return Err(
            "Expected a JSON array, an object with an automations array, or a single automation object"
                .to_string(),
        );
    };
    if items.is_empty() {
        return Err("Automation import payload contains no items".to_string());
    }
    if items.len() > MAX_IMPORT_ITEMS {
        return Err(format!(
            "Automation import exceeds maximum of {MAX_IMPORT_ITEMS} items"
        ));
    }
    for (idx, item) in items.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            return Err(format!("Automation item #{idx} requires a non-empty name"));
        }
        if let Some(trig) = item.get("trigger") {
            validate_trigger_spec(trig).map_err(|e| format!("Automation item #{idx}: {e}"))?;
        }
    }
    Ok(items)
}

pub fn validate_trigger_spec(trigger: &Value) -> Result<(), String> {
    let kind = trigger
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("manual")
        .trim()
        .to_ascii_lowercase();
    if kind == "cron" {
        let expr = trigger
            .get("cron")
            .or_else(|| trigger.get("expression"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if expr.is_empty() {
            return Err("cron trigger requires a cron expression".to_string());
        }
        ParsedCron::parse(expr)?;
    }
    Ok(())
}

fn resolve_effective_project_id(
    db: &DeskDb,
    auto: &AutomationRecord,
    explicit_project_id: Option<&str>,
) -> Option<String> {
    if let Some(pid) = explicit_project_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(pid.to_string());
    }
    if let Some(pid) = auto
        .target
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(pid.to_string());
    }
    db.list_projects(false)
        .ok()
        .and_then(|list| list.into_iter().next().map(|p| p.id))
}

fn build_automation_prompt(auto: &AutomationRecord, trigger_context: Option<&Value>) -> String {
    let base = auto
        .action
        .get("prompt")
        .or_else(|| auto.action.get("text"))
        .or_else(|| auto.action.get("command"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            auto.description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&auto.name);
    match trigger_context {
        Some(ctx) if !ctx.is_null() => {
            let ctx_str = serde_json::to_string(ctx).unwrap_or_default();
            if ctx_str.is_empty() || ctx_str == "{}" {
                base.to_string()
            } else {
                format!("{base}\n\nTrigger context: {ctx_str}")
            }
        }
        _ => base.to_string(),
    }
}

fn resolve_automation_provider(auto: &AutomationRecord) -> String {
    auto.action
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("claude")
        .to_string()
}

pub async fn execute_automation_run(
    runtime: &AutomationRuntime,
    automation_id: &str,
    project_id: Option<&str>,
    triggered_by: &str,
    trigger_context: Option<&Value>,
    slot_work_key: Option<&str>,
    force_when_paused: bool,
) -> Result<AutomationRunRecord, AutomationExecuteError> {
    let db = Arc::clone(&runtime.db);
    let aid = automation_id.to_string();
    let pid_opt = project_id.map(ToString::to_string);
    let trig = triggered_by.to_string();
    let ctx_clone = trigger_context.cloned();
    let wk_clone = slot_work_key.map(ToString::to_string);

    let prepared = tokio::task::spawn_blocking(move || {
        let auto = db.get_automation(&aid)?;
        let eff_pid = resolve_effective_project_id(&db, &auto, pid_opt.as_deref());
        if !force_when_paused && db.is_automation_paused(&auto.id, eff_pid.as_deref())? {
            return Err(AutomationExecuteError::Paused);
        }
        let provider = resolve_automation_provider(&auto);
        let title = format!("[자동화] {}", auto.name);
        let mut session_input = json!({
            "title": title,
            "provider": provider,
            "autonomy": auto.approved_autonomy.as_deref().unwrap_or("supervised"),
        });
        if let Some(ref pid) = eff_pid {
            session_input["projectId"] = json!(pid);
        }
        let (session, _) = db.create_session(&session_input)?;
        let run = db.create_automation_run_with_details(AutomationRunSpec {
            automation_id: &auto.id,
            project_id: eff_pid.as_deref(),
            triggered_by: &trig,
            status: "running",
            session_id: Some(&session.id),
            skip_reason: None,
            work_key_override: wk_clone.as_deref(),
        })?;
        let prompt = build_automation_prompt(&auto, ctx_clone.as_ref());
        let turn_body = json!({
            "text": prompt,
            "clientMessageId": format!("auto-run-{}", run.id),
            "backgroundTrigger": trig != "manual",
        });
        let turn_val = db.append_session_turn_with_model(
            &session.id,
            "message",
            &turn_body,
            None,
            &TurnEffortPatch::default(),
        )?;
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
        let fresh_session = db.get_session(&session.id)?;
        Ok((run, fresh_session, thread_id, turn_id, prompt))
    })
    .await
    .map_err(|e| {
        AutomationExecuteError::Db(DbError::InvalidInput {
            code: "internal_error",
            message: format!("automation dispatch join failed: {e}"),
        })
    })??;

    let (run, session, thread_id, turn_id, prompt) = prepared;
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;

    let mut rx = runtime.realtime.subscribe();
    let watch_db = Arc::clone(&runtime.db);
    let watch_realtime = Arc::clone(&runtime.realtime);
    let watch_run_id = run.id.clone();
    let watch_session_id = session.id.clone();

    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(&runtime.db),
        state: Arc::clone(&runtime.state),
        realtime: Arc::clone(&runtime.realtime),
        data_dir: runtime.data_dir.clone(),
        session,
        thread_id,
        turn_id,
        prompt,
        attachments: Vec::new(),
        is_queued_recovery: false,
    });

    tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(RUN_WATCHER_TIMEOUT_SECS);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Ok(ev)) if ev.session_id.as_deref() == Some(watch_session_id.as_str()) => {
                    let terminal =
                        match ev.event_type.as_str() {
                            "agent.turn.completed" | "turn.completed" => Some(("completed", None)),
                            "agent.turn.failed" | "turn.failed" => Some((
                                "failed",
                                Some(ev.payload.get("error").cloned().unwrap_or_else(
                                    || json!({ "message": "Automation turn failed" }),
                                )),
                            )),
                            "agent.turn.cancelled" | "turn.cancelled" => Some(("cancelled", None)),
                            _ => None,
                        };
                    if let Some((final_status, err_val)) = terminal {
                        let db_fin = Arc::clone(&watch_db);
                        let rid = watch_run_id.clone();
                        let sid = watch_session_id.clone();
                        let st = final_status.to_string();
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Ok(cur) = db_fin.get_automation_run(&rid)
                                && matches!(cur.status.as_str(), "queued" | "running")
                            {
                                let _ = db_fin.update_automation_run_state(
                                    &rid,
                                    &st,
                                    Some(&sid),
                                    err_val.as_ref(),
                                    true,
                                );
                            }
                        })
                        .await;
                        sync_db_events_and_notify(&watch_db, &watch_realtime).await;
                        break;
                    }
                }
                Ok(Ok(_)) => continue,
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(broadcast::error::RecvError::Closed)) | Err(_) => break,
            }
        }
    });

    Ok(run)
}

pub async fn cancel_automation_run_with_turn(
    runtime: Option<&AutomationRuntime>,
    db: &Arc<DeskDb>,
    run_id: &str,
) -> Result<AutomationRunRecord, DbError> {
    let rid = run_id.to_string();
    let db_c = Arc::clone(db);
    let cancelled = tokio::task::spawn_blocking(move || db_c.cancel_automation_run(&rid))
        .await
        .map_err(|e| DbError::InvalidInput {
            code: "internal_error",
            message: format!("cancel join failed: {e}"),
        })??;
    if let (Some(rt), Some(sid)) = (runtime, cancelled.session_id.as_deref()) {
        cancel_active_turn(&rt.state, sid);
        sync_db_events_and_notify(&rt.db, &rt.realtime).await;
    }
    Ok(cancelled)
}

pub async fn run_automation_scheduler_tick(
    runtime: &AutomationRuntime,
    power_gate: &PowerGate,
    sched_state: &mut AutomationSchedulerState,
    now_ms: i64,
) -> Vec<AutomationRunRecord> {
    if now_ms <= sched_state.last_checked_ms {
        return Vec::new();
    }
    power_gate.refresh().await;
    let power_snap = power_gate.power().snapshot();
    if !power_snap.settled || !power_snap.full_wake {
        return Vec::new();
    }

    let window_start = sched_state.last_checked_ms;
    sched_state.last_checked_ms = now_ms;

    let db_list = Arc::clone(&runtime.db);
    let Ok(Ok(automations)) = tokio::task::spawn_blocking(move || db_list.list_automations()).await
    else {
        return Vec::new();
    };

    let mut dispatched = Vec::new();
    for auto in automations {
        if !auto.enabled {
            continue;
        }
        let kind = auto
            .trigger
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("manual");
        if !kind.eq_ignore_ascii_case("cron") {
            continue;
        }
        let expr = auto
            .trigger
            .get("cron")
            .or_else(|| auto.trigger.get("expression"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let Ok(parsed) = ParsedCron::parse(expr) else {
            continue;
        };
        let tz_name = auto.trigger.get("timezone").and_then(Value::as_str);
        let offset = resolve_timezone_offset(tz_name, 0);
        let due = parsed.expand_in_range(window_start, now_ms, offset, 8);
        let Some(latest_due) = due.into_iter().rfind(|ts| *ts > window_start) else {
            continue;
        };

        let slot_min = latest_due / 60_000;
        let slot_key = format!("cron:{}:{slot_min}", auto.id);
        let db_check = Arc::clone(&runtime.db);
        let auto_check = auto.clone();
        let slot_key_check = slot_key.clone();
        let check_res = tokio::task::spawn_blocking(
            move || -> Result<(bool, bool, bool, Option<String>), DbError> {
                let eff_pid = resolve_effective_project_id(&db_check, &auto_check, None);
                let paused = db_check.is_automation_paused(&auto_check.id, eff_pid.as_deref())?;
                if paused {
                    return Ok((true, false, false, eff_pid));
                }
                let already =
                    db_check.has_automation_run_for_work_key(&auto_check.id, &slot_key_check)?;
                if already {
                    return Ok((false, true, false, eff_pid));
                }
                let skip =
                    db_check.consume_automation_skip_next(&auto_check.id, eff_pid.as_deref())?;
                Ok((false, false, skip, eff_pid))
            },
        )
        .await;

        let Ok(Ok((paused, already, skip_next, eff_pid))) = check_res else {
            continue;
        };
        if paused || already {
            continue;
        }
        if skip_next {
            let db_skip = Arc::clone(&runtime.db);
            let aid_skip = auto.id.clone();
            let pid_skip = eff_pid.clone();
            let wk_skip = slot_key.clone();
            if let Ok(Ok(skipped)) = tokio::task::spawn_blocking(move || {
                db_skip.create_automation_run_with_details(AutomationRunSpec {
                    automation_id: &aid_skip,
                    project_id: pid_skip.as_deref(),
                    triggered_by: "cron",
                    status: "skipped",
                    session_id: None,
                    skip_reason: Some("skip_next"),
                    work_key_override: Some(&wk_skip),
                })
            })
            .await
            {
                dispatched.push(skipped);
            }
            continue;
        }
        if let Ok(run) = execute_automation_run(
            runtime,
            &auto.id,
            eff_pid.as_deref(),
            "cron",
            None,
            Some(&slot_key),
            false,
        )
        .await
        {
            dispatched.push(run);
        }
    }
    dispatched
}

fn is_internal_lifecycle_event(event_type: &str) -> bool {
    event_type.starts_with("automation.")
        || event_type.starts_with("turn.")
        || event_type.starts_with("agent.")
        || event_type.starts_with("session.queue.")
        || matches!(
            event_type,
            "session.created" | "session.updated" | "session.archived"
        )
}

pub async fn dispatch_automation_event(
    runtime: &AutomationRuntime,
    event_type: &str,
    project_id: Option<&str>,
    payload: &Value,
) -> Vec<AutomationRunRecord> {
    if is_internal_lifecycle_event(event_type) {
        return Vec::new();
    }
    let db_list = Arc::clone(&runtime.db);
    let Ok(Ok(automations)) = tokio::task::spawn_blocking(move || db_list.list_automations()).await
    else {
        return Vec::new();
    };
    let mut dispatched = Vec::new();
    for auto in automations {
        if !auto.enabled {
            continue;
        }
        let kind = auto
            .trigger
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("manual");
        if !kind.eq_ignore_ascii_case("event") {
            continue;
        }
        let expected_event = auto
            .trigger
            .get("event")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if expected_event.is_empty() || expected_event != event_type {
            continue;
        }
        let target_pid = auto
            .target
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let (Some(want), Some(actual)) = (target_pid, project_id)
            && want != actual
        {
            continue;
        }
        let eff_pid = project_id.or(target_pid);
        if let Ok(run) = execute_automation_run(
            runtime,
            &auto.id,
            eff_pid,
            "event",
            Some(payload),
            None,
            false,
        )
        .await
        {
            dispatched.push(run);
        }
    }
    dispatched
}

pub fn spawn_automation_scheduler(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    power_gate: Arc<PowerGate>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut event_rx = realtime.subscribe();
    let runtime = AutomationRuntime {
        db,
        state,
        realtime,
        data_dir,
    };
    tokio::spawn(async move {
        let mut sched_state = AutomationSchedulerState::new(now_millis());
        let mut ticker = tokio::time::interval(Duration::from_secs(AUTOMATION_SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut events_open = true;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let _ = run_automation_scheduler_tick(
                        &runtime,
                        &power_gate,
                        &mut sched_state,
                        now_millis(),
                    )
                    .await;
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    match ev_res {
                        Ok(ev) => {
                            if let Some(sid) = ev.session_id.clone() {
                                let db_own = Arc::clone(&runtime.db);
                                let owned = tokio::task::spawn_blocking(move || {
                                    db_own.is_automation_run_session(&sid).unwrap_or(false)
                                })
                                .await
                                .unwrap_or(false);
                                if owned {
                                    continue;
                                }
                            }
                            let pid = ev.payload.get("projectId").and_then(Value::as_str);
                            let _ = dispatch_automation_event(
                                &runtime,
                                &ev.event_type,
                                pid,
                                &ev.payload,
                            )
                            .await;
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            events_open = false;
                        }
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}
