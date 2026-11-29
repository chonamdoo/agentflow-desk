use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::canonical_json_string;
use af_desk_db::{DbError, DeskDb};
use af_redact::{SecretVerdict, inspect_json_for_persistence};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Map, Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::routes_batch1::run_db;
use crate::routes_batch4::{Batch4HttpContext, Batch4State};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const RUNNER_WIRE_VERSION: u32 = 1;

/// Shared envelope metadata carried on Desk-to-Runner turn frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerTurnContext<'a> {
    pub v: u32,
    pub bot_id: &'a str,
    pub conversation_id: &'a str,
    pub turn_id: &'a str,
    pub binding_generation: i64,
    pub policy_epoch: i64,
    pub toolset_sha256: &'a str,
    pub skillset_sha256: &'a str,
}

/// Outbound `turn.open` frame parameters.
#[derive(Debug, Clone)]
pub struct TurnOpenFrame<'a> {
    pub ctx: &'a RunnerTurnContext<'a>,
    pub run_id: Option<&'a str>,
    pub memory_pack_sha256: Option<&'a str>,
    pub token_budget: Option<i64>,
    pub tool_mode: Option<&'a str>,
    pub required_capabilities: &'a [&'a str],
    pub input: &'a Value,
}

/// Outbound `tool.result` frame parameters.
#[derive(Debug, Clone)]
pub struct ToolResultFrame<'a> {
    pub ctx: &'a RunnerTurnContext<'a>,
    pub call_id: &'a str,
    pub run_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub outcome: &'a str,
    pub result: &'a Value,
}

/// Outbound `turn.cancel` frame parameters.
#[derive(Debug, Clone)]
pub struct TurnCancelFrame<'a> {
    pub ctx: &'a RunnerTurnContext<'a>,
    pub run_id: Option<&'a str>,
    pub reason: Option<&'a str>,
}

fn base_turn_frame(kind: &str, ctx: &RunnerTurnContext<'_>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("type".to_string(), json!(kind));
    map.insert("v".to_string(), json!(ctx.v));
    map.insert("botId".to_string(), json!(ctx.bot_id));
    map.insert("conversationId".to_string(), json!(ctx.conversation_id));
    map.insert("turnId".to_string(), json!(ctx.turn_id));
    map.insert(
        "bindingGeneration".to_string(),
        json!(ctx.binding_generation),
    );
    map.insert("policyEpoch".to_string(), json!(ctx.policy_epoch));
    map.insert("toolsetSha256".to_string(), json!(ctx.toolset_sha256));
    map.insert("skillsetSha256".to_string(), json!(ctx.skillset_sha256));
    map
}

fn insert_optional_str(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(v) = value.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert(key.to_string(), json!(v));
    }
}

/// Builds an outbound `turn.open` frame from Desk to Runner.
pub fn build_turn_open_frame(frame: &TurnOpenFrame<'_>) -> Value {
    let mut map = base_turn_frame("turn.open", frame.ctx);
    insert_optional_str(&mut map, "runId", frame.run_id);
    insert_optional_str(&mut map, "memoryPackSha256", frame.memory_pack_sha256);
    if let Some(budget) = frame.token_budget {
        map.insert("tokenBudget".to_string(), json!(budget));
    }
    insert_optional_str(&mut map, "toolMode", frame.tool_mode);
    if !frame.required_capabilities.is_empty() {
        map.insert(
            "requiredCapabilities".to_string(),
            json!(frame.required_capabilities),
        );
    }
    map.insert("input".to_string(), frame.input.clone());
    Value::Object(map)
}

/// Builds an outbound `tool.result` frame from Desk to Runner.
pub fn build_tool_result_frame(frame: &ToolResultFrame<'_>) -> Value {
    let mut map = base_turn_frame("tool.result", frame.ctx);
    insert_optional_str(&mut map, "runId", frame.run_id);
    insert_optional_str(&mut map, "stepId", frame.step_id);
    map.insert("callId".to_string(), json!(frame.call_id));
    map.insert("outcome".to_string(), json!(frame.outcome));
    map.insert("result".to_string(), frame.result.clone());
    Value::Object(map)
}

/// Builds an outbound `turn.cancel` frame from Desk to Runner.
pub fn build_turn_cancel_frame(frame: &TurnCancelFrame<'_>) -> Value {
    let mut map = base_turn_frame("turn.cancel", frame.ctx);
    insert_optional_str(&mut map, "runId", frame.run_id);
    insert_optional_str(&mut map, "reason", frame.reason);
    Value::Object(map)
}

const MAX_TRACKED_HUBS: usize = 64;
const MAX_TRACKED_RUNNERS_PER_HUB: usize = 256;
const MAX_TRACKED_EPOCHS_PER_RUNNER: usize = 16;
const MAX_TRACKED_SEQS_PER_EPOCH: usize = 4096;

#[derive(Default)]
struct EpochSeqState {
    last_seq: i64,
    accepted_hashes: HashMap<i64, String>,
    seq_order: VecDeque<i64>,
}

#[derive(Default)]
struct RunnerEventTracker {
    epochs: HashMap<i64, EpochSeqState>,
    epoch_order: VecDeque<i64>,
}

impl RunnerEventTracker {
    fn check_sequence(&self, stream_epoch: i64, seq: i64, payload_sha: &str) -> SeqDecision {
        let Some(state) = self.epochs.get(&stream_epoch) else {
            return if seq > 1 {
                SeqDecision::Gap {
                    from_seq: 1,
                    to_seq: seq - 1,
                }
            } else {
                SeqDecision::Proceed
            };
        };
        if let Some(existing_sha) = state.accepted_hashes.get(&seq) {
            if existing_sha == payload_sha {
                return SeqDecision::Duplicate;
            }
            return SeqDecision::PayloadConflict;
        }
        if seq > state.last_seq + 1 {
            return SeqDecision::Gap {
                from_seq: state.last_seq + 1,
                to_seq: seq - 1,
            };
        }
        SeqDecision::Proceed
    }

    fn note_accepted(&mut self, stream_epoch: i64, seq: i64, payload_sha: String) {
        if !self.epochs.contains_key(&stream_epoch) {
            while self.epoch_order.len() >= MAX_TRACKED_EPOCHS_PER_RUNNER {
                if let Some(evicted_epoch) = self.epoch_order.pop_front() {
                    self.epochs.remove(&evicted_epoch);
                }
            }
            self.epoch_order.push_back(stream_epoch);
        }
        let state = self.epochs.entry(stream_epoch).or_default();
        if !state.accepted_hashes.contains_key(&seq) {
            while state.seq_order.len() >= MAX_TRACKED_SEQS_PER_EPOCH {
                if let Some(evicted_seq) = state.seq_order.pop_front() {
                    state.accepted_hashes.remove(&evicted_seq);
                }
            }
            state.seq_order.push_back(seq);
        }
        state.accepted_hashes.insert(seq, payload_sha);
        state.last_seq = state.last_seq.max(seq);
    }
}

#[derive(Default)]
struct HubRunnerTrackers {
    runners: HashMap<String, RunnerEventTracker>,
    runner_order: VecDeque<String>,
}

impl HubRunnerTrackers {
    fn get_or_insert(&mut self, runner_id: &str) -> &mut RunnerEventTracker {
        if !self.runners.contains_key(runner_id) {
            while self.runner_order.len() >= MAX_TRACKED_RUNNERS_PER_HUB {
                if let Some(evicted) = self.runner_order.pop_front() {
                    self.runners.remove(&evicted);
                }
            }
            self.runner_order.push_back(runner_id.to_string());
        }
        self.runners.entry(runner_id.to_string()).or_default()
    }
}

#[derive(Default)]
struct SharedRunnerTrackerStore {
    hubs: HashMap<usize, HubRunnerTrackers>,
    hub_order: VecDeque<usize>,
}

impl SharedRunnerTrackerStore {
    fn hub_mut(&mut self, hub_key: usize) -> &mut HubRunnerTrackers {
        if !self.hubs.contains_key(&hub_key) {
            while self.hub_order.len() >= MAX_TRACKED_HUBS {
                if let Some(evicted) = self.hub_order.pop_front() {
                    self.hubs.remove(&evicted);
                }
            }
            self.hub_order.push_back(hub_key);
        }
        self.hubs.entry(hub_key).or_default()
    }
}

fn shared_runner_trackers() -> &'static Mutex<SharedRunnerTrackerStore> {
    static STORE: OnceLock<Mutex<SharedRunnerTrackerStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(SharedRunnerTrackerStore::default()))
}

fn hub_tracker_key(realtime: &Arc<Batch4State>) -> usize {
    Arc::as_ptr(realtime) as usize
}

fn check_shared_sequence(
    hub_key: usize,
    runner_id: &str,
    stream_epoch: i64,
    seq: i64,
    payload_sha: &str,
) -> SeqDecision {
    let Ok(mut store) = shared_runner_trackers().lock() else {
        return SeqDecision::Proceed;
    };
    store
        .hub_mut(hub_key)
        .get_or_insert(runner_id)
        .check_sequence(stream_epoch, seq, payload_sha)
}

fn record_shared_accepted(
    hub_key: usize,
    runner_id: &str,
    stream_epoch: i64,
    seq: i64,
    payload_sha: String,
) {
    if let Ok(mut store) = shared_runner_trackers().lock() {
        store
            .hub_mut(hub_key)
            .get_or_insert(runner_id)
            .note_accepted(stream_epoch, seq, payload_sha);
    }
}

enum SeqDecision {
    Proceed,
    Duplicate,
    PayloadConflict,
    Gap { from_seq: i64, to_seq: i64 },
}

fn reject_frame(
    code: &str,
    stream_epoch: Option<i64>,
    seq: Option<i64>,
    extra_reason: Option<&str>,
) -> Value {
    let mut map = Map::new();
    map.insert("type".to_string(), json!("event_rejected"));
    map.insert("code".to_string(), json!(code));
    if let Some(epoch) = stream_epoch {
        map.insert("streamEpoch".to_string(), json!(epoch));
    }
    if let Some(s) = seq {
        map.insert("seq".to_string(), json!(s));
    }
    if let Some(reason) = extra_reason {
        map.insert("reason".to_string(), json!(reason));
    }
    Value::Object(map)
}

fn msg_str_field<'a>(msg: &'a Value, key: &str) -> Option<&'a str> {
    msg.get(key)
        .or_else(|| msg.get("payload").and_then(|p| p.get(key)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn msg_i64_field(msg: &Value, key: &str) -> Option<i64> {
    msg.get(key)
        .or_else(|| msg.get("payload").and_then(|p| p.get(key)))
        .and_then(Value::as_i64)
}

async fn handle_structured_bot_event(
    kind: &str,
    raw_txt: &str,
    msg: Value,
    active_runner_id: &str,
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
) -> Value {
    let Some(stream_epoch) = msg_i64_field(&msg, "streamEpoch").filter(|&v| v >= 0) else {
        return reject_frame(
            "invalid_stream_epoch",
            None,
            msg_i64_field(&msg, "seq"),
            None,
        );
    };
    let Some(seq) = msg_i64_field(&msg, "seq").filter(|&v| v >= 1) else {
        return reject_frame(
            "invalid_runner_seq",
            Some(stream_epoch),
            msg_i64_field(&msg, "seq"),
            None,
        );
    };

    let runner_id = msg_str_field(&msg, "runnerId").unwrap_or(active_runner_id);
    let hub_key = hub_tracker_key(realtime);
    let payload_sha = sha256_lower_hex(canonical_json_string(&msg).as_bytes());
    match check_shared_sequence(hub_key, runner_id, stream_epoch, seq, &payload_sha) {
        SeqDecision::Duplicate => {
            return json!({
                "type": "event_ack",
                "streamEpoch": stream_epoch,
                "seq": seq,
                "duplicate": true
            });
        }
        SeqDecision::PayloadConflict => {
            return reject_frame(
                "runner_seq_payload_conflict",
                Some(stream_epoch),
                Some(seq),
                None,
            );
        }
        SeqDecision::Gap { from_seq, to_seq } => {
            return json!({
                "type": "resend_request",
                "streamEpoch": stream_epoch,
                "fromSeq": from_seq,
                "toSeq": to_seq
            });
        }
        SeqDecision::Proceed => {}
    }

    match inspect_json_for_persistence(raw_txt) {
        SecretVerdict::Clean => {}
        SecretVerdict::Sensitive { reason } => {
            return reject_frame(
                "secret_detected",
                Some(stream_epoch),
                Some(seq),
                Some(reason),
            );
        }
        SecretVerdict::Indeterminate { reason } => {
            return reject_frame(
                "secret_inspection_indeterminate",
                Some(stream_epoch),
                Some(seq),
                Some(reason),
            );
        }
    }

    let Some(bot_id_raw) = msg_str_field(&msg, "botId") else {
        return reject_frame("missing_bot_id", Some(stream_epoch), Some(seq), None);
    };
    let Some(binding_gen) = msg_i64_field(&msg, "bindingGeneration") else {
        return reject_frame(
            "missing_binding_generation",
            Some(stream_epoch),
            Some(seq),
            None,
        );
    };
    let Some(policy_epoch) = msg_i64_field(&msg, "policyEpoch") else {
        return reject_frame("missing_policy_epoch", Some(stream_epoch), Some(seq), None);
    };

    let bot_lookup_id = bot_id_raw.to_string();
    let bot = match run_db(db, move |d| d.get_bot(&bot_lookup_id)).await {
        Ok(b) => b,
        Err(DbError::NotFound { .. }) => {
            return reject_frame("bot_not_found", Some(stream_epoch), Some(seq), None);
        }
        Err(_) => {
            return reject_frame("database_error", Some(stream_epoch), Some(seq), None);
        }
    };

    let current_binding_gen = bot
        .get("bindingGeneration")
        .and_then(Value::as_i64)
        .unwrap_or(1);
    if binding_gen != current_binding_gen {
        return reject_frame(
            "stale_binding_generation",
            Some(stream_epoch),
            Some(seq),
            None,
        );
    }

    let current_policy_epoch = bot.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1);
    if policy_epoch != current_policy_epoch {
        return reject_frame("stale_policy_epoch", Some(stream_epoch), Some(seq), None);
    }

    let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
    if bot_state == "estopped" {
        return reject_frame("estop_active", Some(stream_epoch), Some(seq), None);
    }
    if bot_state == "archived" {
        return reject_frame("bot_archived", Some(stream_epoch), Some(seq), None);
    }

    let canonical_bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id_raw)
        .to_string();
    let event_type = format!("runner.{kind}");
    let persist_payload = json!({
        "runnerId": runner_id,
        "streamEpoch": stream_epoch,
        "seq": seq,
        "botId": canonical_bot_id,
        "bindingGeneration": binding_gen,
        "policyEpoch": policy_epoch,
        "payloadSha256": payload_sha,
        "event": msg
    });

    let db_event_type = event_type.clone();
    let db_payload = persist_payload.clone();
    let db_seq = match run_db(db, move |d| {
        d.append_event(None, &db_event_type, &db_payload)
    })
    .await
    {
        Ok(s) => s,
        Err(_) => {
            return reject_frame("database_error", Some(stream_epoch), Some(seq), None);
        }
    };

    record_shared_accepted(hub_key, runner_id, stream_epoch, seq, payload_sha);
    realtime.publish_event(
        db_seq,
        &event_type,
        Some(canonical_bot_id),
        None,
        persist_payload,
    );
    realtime.notify_db_changed();

    json!({
        "type": "event_ack",
        "streamEpoch": stream_epoch,
        "seq": seq
    })
}

async fn handle_session_lifecycle_event(
    kind: &str,
    msg: Value,
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
) -> Value {
    let event_kind = kind.to_string();
    match run_db(db, move |d| {
        d.apply_runner_session_lifecycle_event(&event_kind, &msg)
    })
    .await
    {
        Ok(Some((session, seq))) => {
            realtime
                .last_broadcast_seq
                .fetch_max(seq, std::sync::atomic::Ordering::AcqRel);
            realtime.publish_event(
                seq,
                "session.updated",
                None,
                Some(session.id.clone()),
                json!({ "session": session }),
            );
            realtime.notify_db_changed();
            json!({
                "type": "lifecycle_recorded",
                "recorded": true,
                "event": kind,
                "sessionId": session.id,
                "status": session.status,
                "seq": seq,
                "session": session
            })
        }
        Ok(None) => json!({
            "type": "lifecycle_recorded",
            "recorded": false,
            "event": kind
        }),
        Err(err) => json!({
            "type": "lifecycle_error",
            "code": "database_error",
            "message": err.to_string(),
            "event": kind
        }),
    }
}

/// Handles `GET /runner/status` returning registered runner records.
pub async fn handle_status(ctx: &Batch4HttpContext<'_>) -> Response<Full<Bytes>> {
    match run_db(ctx.db, |db| db.list_runners()).await {
        Ok(runners) => json_response_opts(
            StatusCode::OK,
            &json!({ "runners": runners }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database_error",
            &err.to_string(),
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

/// Serves the `/runner` WebSocket connection with welcome/heartbeat/ack and hardened bot events.
pub async fn serve_runner_ws(upgraded: Upgraded, db: Arc<DeskDb>, realtime: Arc<Batch4State>) {
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    let mut active_runner_id = "home-runner".to_string();

    while let Some(incoming) = ws.next().await {
        match incoming {
            Ok(Message::Text(txt)) => {
                let msg = serde_json::from_str::<Value>(&txt).unwrap_or(Value::Null);
                let kind = msg
                    .get("type")
                    .or_else(|| msg.get("event"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                match kind.as_str() {
                    "welcome" => {
                        let id = msg
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("home-runner")
                            .to_string();
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| id.clone());
                        let backend = msg
                            .get("backend")
                            .and_then(Value::as_str)
                            .unwrap_or("local")
                            .to_string();
                        let is_home = msg.get("isHome").and_then(Value::as_bool).unwrap_or(true);
                        let version = msg
                            .get("version")
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        active_runner_id = rid.clone();
                        let db_id = id.clone();
                        let db_rid = rid.clone();
                        let _ = run_db(&db, move |d| {
                            d.upsert_runner(
                                &db_id,
                                &backend,
                                is_home,
                                Some(&db_rid),
                                "ready",
                                version.as_deref(),
                            )
                        })
                        .await;
                        realtime.publish_event(
                            0,
                            "runner.welcome",
                            None,
                            None,
                            json!({ "id": id, "runnerId": rid, "state": "ready" }),
                        );
                        realtime.notify_db_changed();
                        let ack = json!({ "type": "welcome_ack", "runnerId": active_runner_id });
                        if ws
                            .send(Message::Text(ack.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "heartbeat" => {
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .unwrap_or(&active_runner_id)
                            .to_string();
                        let _ = run_db(&db, move |d| d.touch_runner_heartbeat(&rid, Some("ready")))
                            .await;
                        let pong = json!({ "type": "heartbeat_ack" });
                        if ws
                            .send(Message::Text(pong.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "ack" => {
                        let rid = msg
                            .get("runnerId")
                            .and_then(Value::as_str)
                            .unwrap_or(&active_runner_id)
                            .to_string();
                        let seq = msg.get("seq").and_then(Value::as_i64).unwrap_or(0);
                        let _ = run_db(&db, move |d| d.update_runner_ack(&rid, seq)).await;
                        let reply = json!({ "type": "ack_recorded", "seq": seq });
                        if ws
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "tool.proposed" | "tool.observed" | "turn.output" => {
                        let reply = handle_structured_bot_event(
                            &kind,
                            &txt,
                            msg,
                            &active_runner_id,
                            &db,
                            &realtime,
                        )
                        .await;
                        if ws
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    "turn.completed" | "turn.failed" | "turn.cancelled" | "session.idle"
                    | "session.end" | "SessionEnd" => {
                        let reply =
                            handle_session_lifecycle_event(&kind, msg, &db, &realtime).await;
                        if ws
                            .send(Message::Text(reply.to_string().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ => {
                        realtime.publish_event(0, "runner.event", None, None, msg);
                    }
                }
            }
            Ok(Message::Ping(data)) => {
                if ws.send(Message::Pong(data)).await.is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }
}
