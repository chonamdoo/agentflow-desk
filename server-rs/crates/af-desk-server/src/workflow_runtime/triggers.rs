use std::collections::HashMap;
use std::sync::Arc;

use af_desk_db::migrate::DbError;
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_desk_db::{
    BotWorkflowTriggerDedupStore, ClaimWorkflowTriggerInput, DeskDb, WorkflowTriggerClaimOutcome,
    WorkflowTriggerKind,
};
use serde_json::{Value, json};

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::schedule::{ParsedCron, resolve_timezone_offset};

#[derive(Debug, Clone)]
pub struct WorkflowTriggerEvent {
    pub event_id: String,
    pub event_type: String,
    pub scope_project_id: Option<String>,
    pub origin_workflow_run_id: Option<String>,
    pub payload: Value,
    pub occurred_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowEventCursor {
    Uninitialized {
        subscribed_at_ms: i64,
        subscribed_at_ts: String,
        earliest_live_seq: Option<i64>,
        saw_lag: bool,
    },
    Synced(i64),
    NeedsReplay(i64),
}

impl Default for WorkflowEventCursor {
    fn default() -> Self {
        Self::Synced(0)
    }
}

#[derive(Debug, Default, Clone)]
pub struct WorkflowTriggerCursors {
    pub event_cursor: WorkflowEventCursor,
    pub last_schedule_eval_ms: HashMap<String, i64>,
}

impl WorkflowTriggerCursors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_boot_capture(
        initial_seq: Option<i64>,
        subscribed_at_ms: i64,
        subscribed_at_ts: String,
    ) -> Self {
        let event_cursor = match initial_seq {
            Some(seq) => WorkflowEventCursor::Synced(seq),
            None => WorkflowEventCursor::Uninitialized {
                subscribed_at_ms,
                subscribed_at_ts,
                earliest_live_seq: None,
                saw_lag: false,
            },
        };
        Self {
            event_cursor,
            last_schedule_eval_ms: HashMap::new(),
        }
    }

    pub fn last_event_seq(&self) -> Option<i64> {
        match self.event_cursor {
            WorkflowEventCursor::Uninitialized { .. } => None,
            WorkflowEventCursor::Synced(seq) | WorkflowEventCursor::NeedsReplay(seq) => Some(seq),
        }
    }

    pub fn needs_event_replay(&self) -> bool {
        matches!(self.event_cursor, WorkflowEventCursor::NeedsReplay(_))
    }

    pub fn mark_needs_replay(&mut self) {
        match &mut self.event_cursor {
            WorkflowEventCursor::Uninitialized { saw_lag, .. } => *saw_lag = true,
            WorkflowEventCursor::Synced(seq) => {
                self.event_cursor = WorkflowEventCursor::NeedsReplay(*seq);
            }
            WorkflowEventCursor::NeedsReplay(_) => {}
        }
    }

    pub fn record_uninitialized_live_seq(&mut self, seq: i64) {
        if seq <= 0 {
            return;
        }
        if let WorkflowEventCursor::Uninitialized {
            earliest_live_seq, ..
        } = &mut self.event_cursor
        {
            *earliest_live_seq = Some(earliest_live_seq.map_or(seq, |existing| existing.min(seq)));
        }
    }

    pub fn advance_event_seq_if_synced(&mut self, seq: i64) {
        if let WorkflowEventCursor::Synced(current) = &mut self.event_cursor
            && seq > *current
        {
            *current = seq;
        }
    }
}

#[derive(Debug, Clone)]
struct EnabledWorkflowDef {
    workflow_id: String,
    bot_id: String,
    version: i64,
    trigger: Value,
    created_at_ms: i64,
    updated_at_ms: i64,
}

const WORKFLOW_SCHEDULE_MAX_LATENESS_MS: i64 = 10 * 60 * 1000;

fn list_enabled_workflow_definitions(db: &DeskDb) -> Result<Vec<EnabledWorkflowDef>, DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT workflow_id, bot_id, version, trigger_json, created_at, updated_at \
             FROM workflow_definitions \
             WHERE enabled = 1 \
             ORDER BY updated_at ASC, workflow_id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let trig_raw: String = r.get(3)?;
                let trigger =
                    serde_json::from_str(&trig_raw).unwrap_or_else(|_| json!({ "type": "manual" }));
                Ok(EnabledWorkflowDef {
                    workflow_id: r.get(0)?,
                    bot_id: r.get(1)?,
                    version: r.get(2)?,
                    trigger,
                    created_at_ms: r.get(4)?,
                    updated_at_ms: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn registration_watermark_ms(def: &EnabledWorkflowDef) -> i64 {
    def.created_at_ms.max(def.updated_at_ms)
}

fn is_retryable_claim_db_error(err: &DbError) -> bool {
    matches!(err, DbError::Sqlite(_) | DbError::Io(_) | DbError::Poisoned)
}

fn start_claimed_triggered_run(
    db: &DeskDb,
    def: &EnabledWorkflowDef,
    trigger_kind: WorkflowTriggerKind,
    dedup_key: &str,
    proposed_run_id: String,
    initial_state: Value,
    now_ms: i64,
) -> Result<Option<String>, DbError> {
    let start_body = json!({
        "workflowRunId": proposed_run_id,
        "initialState": initial_state,
        "taint": if trigger_kind == WorkflowTriggerKind::Manual { 0 } else { 1 },
        "authorityCeiling": if trigger_kind == WorkflowTriggerKind::Manual { 3 } else { 1 },
    });
    match db.start_bot_workflow_run_with_delegate_af(&def.bot_id, &def.workflow_id, &start_body) {
        Ok(_) => Ok(Some(proposed_run_id)),
        Err(err) => {
            let _ = db.with_conn(|conn| {
                conn.execute(
                    "UPDATE workflow_trigger_firings SET status = 'failed', updated_at = ?4 \
                     WHERE workflow_id = ?1 AND workflow_version = ?2 AND dedup_key = ?3",
                    af_desk_db::rusqlite::params![def.workflow_id, def.version, dedup_key, now_ms],
                )?;
                Ok(())
            });
            Err(err)
        }
    }
}

fn claim_and_start_triggered_run(
    db: &DeskDb,
    def: &EnabledWorkflowDef,
    trigger_kind: WorkflowTriggerKind,
    dedup_key: &str,
    origin_workflow_run_id: Option<&str>,
    initial_state: Value,
    now_ms: i64,
) -> Result<Option<String>, DbError> {
    let proposed_run_id = format!("wfr_trg_{}", new_uuid());
    let claim_outcome = db.try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
        workflow_id: def.workflow_id.clone(),
        workflow_version: def.version,
        trigger_kind,
        dedup_key: dedup_key.to_string(),
        bot_id: def.bot_id.clone(),
        origin_workflow_run_id: origin_workflow_run_id.map(ToString::to_string),
        claimed_workflow_run_id: Some(proposed_run_id.clone()),
        now_ms,
    })?;
    match claim_outcome {
        WorkflowTriggerClaimOutcome::Claimed(_) => {}
        WorkflowTriggerClaimOutcome::Duplicate(_)
        | WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. } => {
            return Ok(None);
        }
    }
    start_claimed_triggered_run(
        db,
        def,
        trigger_kind,
        dedup_key,
        proposed_run_id,
        initial_state,
        now_ms,
    )
}

pub fn is_workflow_or_webhook_origin_event(event_type: &str, payload: &Value) -> bool {
    if payload
        .get("workflowRunId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    if event_type == "bot.chat.message" {
        let conv_id = payload
            .get("conversationId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if conv_id.starts_with("wf-run-") || conv_id.starts_with("webhook-") {
            return true;
        }
    }
    false
}

pub async fn dispatch_workflow_event_trigger(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    event: WorkflowTriggerEvent,
) -> Result<Vec<String>, DbError> {
    if is_workflow_or_webhook_origin_event(&event.event_type, &event.payload)
        && event.origin_workflow_run_id.is_none()
    {
        return Ok(Vec::new());
    }
    let canonical_event =
        crate::automation_engine::canonical_automation_event_name(&event.event_type).to_string();
    if canonical_event == "issue.commented"
        && let Some(arr) = event.payload.get("comments").and_then(Value::as_array)
        && !arr.is_empty()
        && arr
            .iter()
            .all(|c| c.get("fromSelf").and_then(Value::as_bool) == Some(true))
    {
        return Ok(Vec::new());
    }
    let safe_payload = crate::automation_engine::sanitize_automation_event_payload(
        &canonical_event,
        &event.payload,
    );
    let db_run = Arc::clone(db);
    let (started, first_claim_err) = run_db(&db_run, move |d| {
        let defs = list_enabled_workflow_definitions(d)?;
        let mut started_runs = Vec::new();
        let mut first_claim_err: Option<DbError> = None;
        for def in defs {
            if def.trigger.get("type").and_then(Value::as_str) != Some("event") {
                continue;
            }
            if event.occurred_at_ms < registration_watermark_ms(&def) {
                continue;
            }
            let Some(expected_event) = def.trigger.get("event").and_then(Value::as_str) else {
                continue;
            };
            if crate::automation_engine::canonical_automation_event_name(expected_event)
                != canonical_event
            {
                continue;
            }
            if let Some(expected_scope) = def.trigger.get("scope").and_then(Value::as_str)
                && !expected_scope.trim().is_empty()
                && event.scope_project_id.as_deref() != Some(expected_scope)
            {
                continue;
            }
            let dedup_key = sha256_lower_hex(
                format!(
                    "event:{}:{}:{}",
                    def.workflow_id, def.version, event.event_id
                )
                .as_bytes(),
            );
            let initial_state = json!({
                "trigger": {
                    "type": "event",
                    "event": canonical_event.clone(),
                    "eventId": event.event_id,
                    "scope": event.scope_project_id,
                    "payload": safe_payload.clone(),
                }
            });
            let proposed_run_id = format!("wfr_trg_{}", new_uuid());
            match d.try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: def.workflow_id.clone(),
                workflow_version: def.version,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: dedup_key.clone(),
                bot_id: def.bot_id.clone(),
                origin_workflow_run_id: event.origin_workflow_run_id.clone(),
                claimed_workflow_run_id: Some(proposed_run_id.clone()),
                now_ms: event.occurred_at_ms,
            }) {
                Ok(WorkflowTriggerClaimOutcome::Claimed(_)) => {}
                Ok(
                    WorkflowTriggerClaimOutcome::Duplicate(_)
                    | WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. },
                ) => continue,
                Err(err) => {
                    if is_retryable_claim_db_error(&err) && first_claim_err.is_none() {
                        first_claim_err = Some(err);
                    }
                    continue;
                }
            }
            if let Ok(Some(run_id)) = start_claimed_triggered_run(
                d,
                &def,
                WorkflowTriggerKind::Event,
                &dedup_key,
                proposed_run_id,
                initial_state,
                event.occurred_at_ms,
            ) {
                started_runs.push(run_id);
            }
        }
        Ok((started_runs, first_claim_err))
    })
    .await?;
    if !started.is_empty() {
        sync_db_events_and_notify(db, realtime).await;
    }
    if let Some(err) = first_claim_err {
        return Err(err);
    }
    Ok(started)
}

pub async fn dispatch_workflow_watch_triggers(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    now_ms: i64,
) -> Result<Vec<String>, DbError> {
    let db_run = Arc::clone(db);
    let started = run_db(&db_run, move |d| {
        let defs = list_enabled_workflow_definitions(d)?;
        let mut started_runs = Vec::new();
        let mut cache: HashMap<String, Vec<Value>> = HashMap::new();
        for def in defs {
            if def.trigger.get("type").and_then(Value::as_str) != Some("watch") {
                continue;
            }
            let Some(watch_id) = def.trigger.get("watchId").and_then(Value::as_str) else {
                continue;
            };
            let cursors = match cache.get(&def.bot_id) {
                Some(list) => list,
                None => {
                    let loaded = d.list_bot_watch_cursors(Some(&def.bot_id))?;
                    cache.entry(def.bot_id.clone()).or_insert(loaded)
                }
            };
            let Some(cursor) = cursors
                .iter()
                .find(|c| c.get("watchId").and_then(Value::as_str) == Some(watch_id))
            else {
                continue;
            };
            let baseline_recorded = cursor
                .get("baselineRecorded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let watch_disabled = cursor
                .get("watchDisabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let change_seq = cursor.get("changeSeq").and_then(Value::as_i64).unwrap_or(0);
            let updated_at = cursor.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
            if !baseline_recorded || watch_disabled || change_seq <= 0 {
                continue;
            }
            if updated_at < registration_watermark_ms(&def) {
                continue;
            }
            let dedup_key = sha256_lower_hex(
                format!(
                    "watch:{}:{}:{watch_id}:{change_seq}",
                    def.workflow_id, def.version
                )
                .as_bytes(),
            );
            let initial_state = json!({
                "trigger": {
                    "type": "watch",
                    "watchId": watch_id,
                    "changeSeq": change_seq,
                    "digest": cursor.get("lastDigestSha256"),
                }
            });
            if let Ok(Some(run_id)) = claim_and_start_triggered_run(
                d,
                &def,
                WorkflowTriggerKind::Watch,
                &dedup_key,
                None,
                initial_state,
                now_ms,
            ) {
                started_runs.push(run_id);
            }
        }
        Ok(started_runs)
    })
    .await?;
    if !started.is_empty() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(started)
}

pub async fn evaluate_workflow_schedule_triggers(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    cursors: &mut WorkflowTriggerCursors,
    now_ms: i64,
) -> Result<Vec<String>, DbError> {
    let prev_map = cursors.last_schedule_eval_ms.clone();
    let db_run = Arc::clone(db);
    let (next_map, started) = run_db(&db_run, move |d| {
        let defs = list_enabled_workflow_definitions(d)?;
        let mut updated_map = prev_map;
        let mut started_runs = Vec::new();
        for def in defs {
            if def.trigger.get("type").and_then(Value::as_str) != Some("schedule") {
                continue;
            }
            let Some(cron_expr) = def.trigger.get("cron").and_then(Value::as_str) else {
                continue;
            };
            let Ok(parsed) = ParsedCron::parse(cron_expr) else {
                continue;
            };
            let offset =
                resolve_timezone_offset(def.trigger.get("timezone").and_then(Value::as_str), 0);
            let watermark = registration_watermark_ms(&def);
            let key = format!("{}:{}", def.workflow_id, def.version);
            let since = updated_map
                .get(&key)
                .copied()
                .unwrap_or(watermark)
                .max(watermark);
            if now_ms <= since {
                updated_map.insert(key, since);
                continue;
            }
            let scan_start_ms = since
                .saturating_add(1)
                .max(now_ms.saturating_sub(WORKFLOW_SCHEDULE_MAX_LATENESS_MS));
            if let Some(slot_ms) = parsed.latest_in_range(scan_start_ms, now_ms, offset) {
                let dedup_key = sha256_lower_hex(
                    format!("schedule:{}:{}:{slot_ms}", def.workflow_id, def.version).as_bytes(),
                );
                let initial_state = json!({
                    "trigger": {
                        "type": "schedule",
                        "cron": cron_expr,
                        "timezone": def.trigger.get("timezone"),
                        "slotMs": slot_ms,
                    }
                });
                if let Ok(Some(run_id)) = claim_and_start_triggered_run(
                    d,
                    &def,
                    WorkflowTriggerKind::Schedule,
                    &dedup_key,
                    None,
                    initial_state,
                    now_ms,
                ) {
                    started_runs.push(run_id);
                }
            }
            updated_map.insert(key, now_ms);
        }
        Ok((updated_map, started_runs))
    })
    .await?;
    cursors.last_schedule_eval_ms = next_map;
    if !started.is_empty() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(started)
}

const WORKFLOW_EVENT_REPLAY_BATCH_SIZE: i64 = 200;

fn load_event_seq_floor_since(
    db: &DeskDb,
    subscribed_at_ms: i64,
    subscribed_at_ts: &str,
) -> Result<i64, DbError> {
    db.with_conn(|conn| {
        let floor_seq: i64 = conn.query_row(
            "SELECT COALESCE(MIN(seq) - 1, (SELECT COALESCE(MAX(seq), 0) FROM events)) \
             FROM events \
             WHERE (typeof(ts) = 'integer' AND ts >= ?1) \
                OR (typeof(ts) = 'text' AND length(ts) > 0 AND ts NOT GLOB '*[^0-9]*' AND CAST(ts AS INTEGER) >= ?1) \
                OR (typeof(ts) = 'text' AND ts GLOB '*[^0-9]*' AND ts >= ?2)",
            af_desk_db::rusqlite::params![subscribed_at_ms, subscribed_at_ts],
            |row| row.get(0),
        )?;
        Ok(floor_seq)
    })
}

pub(crate) async fn ensure_workflow_event_cursor_initialized(
    db: &Arc<DeskDb>,
    cursors: &mut WorkflowTriggerCursors,
) -> Result<i64, DbError> {
    let (subscribed_at_ms, subscribed_at_ts, earliest_live_seq, saw_lag) =
        match &cursors.event_cursor {
            WorkflowEventCursor::Synced(seq) | WorkflowEventCursor::NeedsReplay(seq) => {
                return Ok(*seq);
            }
            WorkflowEventCursor::Uninitialized {
                subscribed_at_ms,
                subscribed_at_ts,
                earliest_live_seq,
                saw_lag,
            } => (
                *subscribed_at_ms,
                subscribed_at_ts.clone(),
                *earliest_live_seq,
                *saw_lag,
            ),
        };
    let db_head = Arc::clone(db);
    let head_seq = run_db(&db_head, |d| d.head_seq()).await?;
    let init_seq = if saw_lag {
        let db_floor = Arc::clone(db);
        let floor_seq = run_db(&db_floor, move |d| {
            load_event_seq_floor_since(d, subscribed_at_ms, &subscribed_at_ts)
        })
        .await?;
        match earliest_live_seq {
            Some(earliest) if earliest > 0 => floor_seq.min(earliest.saturating_sub(1)),
            _ => floor_seq,
        }
    } else {
        match earliest_live_seq {
            Some(earliest) if earliest > 0 => head_seq.min(earliest.saturating_sub(1)),
            _ => head_seq,
        }
    };
    cursors.event_cursor = WorkflowEventCursor::NeedsReplay(init_seq);
    Ok(init_seq)
}

pub async fn replay_workflow_events_from_cursor(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    cursors: &mut WorkflowTriggerCursors,
    now_ms: i64,
) -> Result<Vec<String>, DbError> {
    let mut current_seq = ensure_workflow_event_cursor_initialized(db, cursors).await?;
    let db_head = Arc::clone(db);
    let target_seq = match run_db(&db_head, |d| d.head_seq()).await {
        Ok(seq) => seq,
        Err(err) => {
            cursors.event_cursor = WorkflowEventCursor::NeedsReplay(current_seq);
            return Err(err);
        }
    };
    let mut started = Vec::new();
    while current_seq < target_seq {
        let since_seq = current_seq;
        let db_load = Arc::clone(db);
        let load_res = run_db(&db_load, move |d| {
            d.with_conn(|conn| {
                let (mut records, timestamps) = {
                    let mut stmt = conn.prepare(
                        "SELECT seq, session_id, type, payload, ts \
                         FROM events \
                         WHERE seq > ?1 AND seq <= ?2 \
                         ORDER BY seq ASC LIMIT ?3",
                    )?;
                    let rows = stmt.query_map(
                        af_desk_db::rusqlite::params![
                            since_seq,
                            target_seq,
                            WORKFLOW_EVENT_REPLAY_BATCH_SIZE
                        ],
                        |r| {
                            let seq: i64 = r.get(0)?;
                            let session_id: Option<String> = r.get(1)?;
                            let event_type: String = r.get(2)?;
                            let raw_payload: String = r.get(3)?;
                            let ts: i64 = match r.get_ref(4)? {
                                af_desk_db::rusqlite::types::ValueRef::Integer(n) => n,
                                af_desk_db::rusqlite::types::ValueRef::Text(bytes) => {
                                    let s = std::str::from_utf8(bytes).unwrap_or("");
                                    s.parse::<i64>()
                                        .ok()
                                        .or_else(|| {
                                            chrono::DateTime::parse_from_rfc3339(s)
                                                .ok()
                                                .map(|dt| dt.timestamp_millis())
                                        })
                                        .unwrap_or(0)
                                }
                                _ => 0,
                            };
                            let payload: Value =
                                serde_json::from_str(&raw_payload).unwrap_or_else(|_| json!({}));
                            Ok((
                                af_desk_db::models::EventRecord {
                                    seq,
                                    session_id,
                                    event_type,
                                    payload,
                                    ts: String::new(),
                                },
                                ts,
                            ))
                        },
                    )?;
                    let mut recs = Vec::new();
                    let mut ts_list = Vec::new();
                    for row in rows {
                        let (rec, ts) = row?;
                        recs.push(rec);
                        ts_list.push(ts);
                    }
                    (recs, ts_list)
                };
                let max_seq = records.last().map(|ev| ev.seq).unwrap_or(since_seq);
                let keep =
                    af_desk_db::write_realtime::hydrate_event_payloads_on_conn(conn, &mut records)?;
                let hydrated = records
                    .into_iter()
                    .zip(timestamps)
                    .zip(keep)
                    .filter_map(|((ev, ts), retained)| {
                        retained.then_some((ev.seq, ev.event_type, ev.payload, ts))
                    })
                    .collect::<Vec<_>>();
                Ok((max_seq, hydrated))
            })
        })
        .await;
        let (max_scanned_seq, events) = match load_res {
            Ok(batch) => batch,
            Err(err) => {
                cursors.event_cursor = WorkflowEventCursor::NeedsReplay(current_seq);
                return Err(err);
            }
        };
        if max_scanned_seq <= since_seq {
            break;
        }
        for (seq, event_type, payload, ts) in events {
            let scope = payload
                .get("projectId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let origin_run = payload
                .get("workflowRunId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let mut runs = match dispatch_workflow_event_trigger(
                db,
                realtime,
                WorkflowTriggerEvent {
                    event_id: format!("db:{seq}"),
                    event_type,
                    scope_project_id: scope,
                    origin_workflow_run_id: origin_run,
                    payload,
                    occurred_at_ms: if ts > 0 { ts } else { now_ms },
                },
            )
            .await
            {
                Ok(runs) => runs,
                Err(err) => {
                    cursors.event_cursor = WorkflowEventCursor::NeedsReplay(current_seq);
                    return Err(err);
                }
            };
            if seq > current_seq {
                current_seq = seq;
            }
            started.append(&mut runs);
        }
        if max_scanned_seq > current_seq {
            current_seq = max_scanned_seq;
        }
    }
    cursors.event_cursor = WorkflowEventCursor::Synced(current_seq);
    Ok(started)
}

pub async fn evaluate_workflow_triggers_tick(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    cursors: &mut WorkflowTriggerCursors,
    now_ms: i64,
) -> Result<Vec<String>, DbError> {
    let mut started = Vec::new();
    started.extend(evaluate_workflow_schedule_triggers(db, realtime, cursors, now_ms).await?);
    let _ =
        crate::workflow_runtime::watch_poller::poll_bot_watch_targets(db, realtime, now_ms).await;
    started.extend(dispatch_workflow_watch_triggers(db, realtime, now_ms).await?);
    started.extend(replay_workflow_events_from_cursor(db, realtime, cursors, now_ms).await?);
    Ok(started)
}
