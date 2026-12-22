use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::canonical_json_string;
use af_desk_db::write_realtime::{RunnerBotMeta, RunnerCommitOutcome, RunnerStructuredEventInput};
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

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::routes_batch1::run_db;
use crate::routes_batch4::Batch4HttpContext;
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

#[cfg(any(test, feature = "test-support"))]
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

#[cfg(any(test, feature = "test-support"))]
fn insert_optional_str(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(v) = value.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert(key.to_string(), json!(v));
    }
}

/// Builds an outbound `turn.open` frame from Desk to Runner.
#[cfg(any(test, feature = "test-support"))]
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
#[cfg(any(test, feature = "test-support"))]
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
#[cfg(any(test, feature = "test-support"))]
pub fn build_turn_cancel_frame(frame: &TurnCancelFrame<'_>) -> Value {
    let mut map = base_turn_frame("turn.cancel", frame.ctx);
    insert_optional_str(&mut map, "runId", frame.run_id);
    insert_optional_str(&mut map, "reason", frame.reason);
    Value::Object(map)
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

fn validate_bot_frame_meta(
    raw_txt: &str,
    msg: &Value,
) -> Result<(String, i64, i64), (&'static str, Option<String>)> {
    match inspect_json_for_persistence(raw_txt) {
        SecretVerdict::Clean => {}
        SecretVerdict::Sensitive { reason } => {
            return Err(("secret_detected", Some(reason.to_string())));
        }
        SecretVerdict::Indeterminate { reason } => {
            return Err(("secret_inspection_indeterminate", Some(reason.to_string())));
        }
    }

    let Some(bot_id_raw) = msg_str_field(msg, "botId") else {
        return Err(("missing_bot_id", None));
    };
    let Some(binding_gen) = msg_i64_field(msg, "bindingGeneration") else {
        return Err(("missing_binding_generation", None));
    };
    let Some(policy_epoch) = msg_i64_field(msg, "policyEpoch") else {
        return Err(("missing_policy_epoch", None));
    };
    Ok((bot_id_raw.to_string(), binding_gen, policy_epoch))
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

    let runner_id = msg_str_field(&msg, "runnerId")
        .unwrap_or(active_runner_id)
        .to_string();
    let payload_sha = sha256_lower_hex(canonical_json_string(&msg).as_bytes());
    let precheck = validate_bot_frame_meta(raw_txt, &msg);
    let event_type = format!("runner.{kind}");

    let commit_outcome = run_db(db, move |d| {
        let bot_meta = match &precheck {
            Ok((bot_id_raw, binding_generation, policy_epoch)) => Ok(RunnerBotMeta {
                bot_id_raw: bot_id_raw.as_str(),
                binding_generation: *binding_generation,
                policy_epoch: *policy_epoch,
            }),
            Err((code, reason)) => Err((*code, reason.clone())),
        };
        d.commit_runner_structured_event(RunnerStructuredEventInput {
            runner_id: &runner_id,
            stream_epoch,
            seq,
            payload_sha256: &payload_sha,
            event_type: &event_type,
            raw_event: &msg,
            bot_meta,
        })
    })
    .await;

    match commit_outcome {
        Ok(RunnerCommitOutcome::Committed { .. }) => {
            sync_db_events_and_notify(db, realtime).await;
            json!({
                "type": "event_ack",
                "streamEpoch": stream_epoch,
                "seq": seq
            })
        }
        Ok(RunnerCommitOutcome::Duplicate) => json!({
            "type": "event_ack",
            "streamEpoch": stream_epoch,
            "seq": seq,
            "duplicate": true
        }),
        Ok(RunnerCommitOutcome::PayloadConflict) => reject_frame(
            "runner_seq_payload_conflict",
            Some(stream_epoch),
            Some(seq),
            None,
        ),
        Ok(RunnerCommitOutcome::ResumeRequired { last_seq }) => json!({
            "type": "event_rejected",
            "code": "resume_required",
            "streamEpoch": stream_epoch,
            "seq": seq,
            "lastSeq": last_seq
        }),
        Ok(RunnerCommitOutcome::Gap { from_seq, to_seq }) => json!({
            "type": "resend_request",
            "streamEpoch": stream_epoch,
            "fromSeq": from_seq,
            "toSeq": to_seq
        }),
        Ok(RunnerCommitOutcome::StaleStreamEpoch { current_epoch }) => json!({
            "type": "event_rejected",
            "code": "stale_stream_epoch",
            "streamEpoch": stream_epoch,
            "currentStreamEpoch": current_epoch,
            "seq": seq
        }),
        Ok(RunnerCommitOutcome::Rejected { code, reason }) => {
            reject_frame(code, Some(stream_epoch), Some(seq), reason.as_deref())
        }
        Err(_) => reject_frame("database_error", Some(stream_epoch), Some(seq), None),
    }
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
            sync_db_events_and_notify(db, realtime).await;
            match af_desk_db::serialize_session_record_value(&session) {
                Ok(session_value) => json!({
                    "type": "lifecycle_recorded",
                    "recorded": true,
                    "event": kind,
                    "sessionId": session.id,
                    "status": session.status,
                    "seq": seq,
                    "session": session_value
                }),
                Err(err) => json!({
                    "type": "lifecycle_error",
                    "code": "invalid_session_role",
                    "message": err.to_string(),
                    "event": kind
                }),
            }
        }
        Ok(None) => json!({
            "type": "lifecycle_recorded",
            "recorded": false,
            "event": kind
        }),
        Err(af_desk_db::DbError::InvalidInput { code, message }) => json!({
            "type": "lifecycle_error",
            "code": code,
            "message": message,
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

/// Serves the `/runner` WebSocket connection with welcome/heartbeat/durable ACK and hardened bot events.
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
                        let ack_rid = active_runner_id.clone();
                        let last_acked_seq = run_db(&db, move |d| d.get_runner_ack(&ack_rid))
                            .await
                            .unwrap_or(0);
                        sync_db_events_and_notify(&db, &realtime).await;
                        let ack = json!({
                            "type": "welcome_ack",
                            "runnerId": active_runner_id,
                            "lastAckedSeq": last_acked_seq
                        });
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
                        let Some(seq) = msg.get("seq").and_then(Value::as_i64).filter(|&s| s >= 0)
                        else {
                            let err_frame = reject_frame(
                                "invalid_ack_seq",
                                None,
                                msg.get("seq").and_then(Value::as_i64),
                                None,
                            );
                            if ws
                                .send(Message::Text(err_frame.to_string().into()))
                                .await
                                .is_err()
                            {
                                break;
                            }
                            continue;
                        };
                        let reply = match run_db(&db, move |d| d.record_runner_ack(&rid, seq)).await
                        {
                            Ok(last_acked_seq) => json!({
                                "type": "ack_recorded",
                                "seq": seq,
                                "lastAckedSeq": last_acked_seq
                            }),
                            Err(err) => json!({
                                "type": "ack_error",
                                "code": "database_error",
                                "message": err.to_string(),
                                "seq": seq
                            }),
                        };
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
