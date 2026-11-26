use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;

use crate::bots::{BotBrowserScreenshotEvent, BotBrowserStepEvent, BotBrowserWallEvent};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use crate::client::DeskClient;
use crate::digest::sha256_u64;
use crate::error::DeskError;
use crate::provider_accounts::{ProviderFailoverEvent, parse_provider_failover_event};
use crate::qa::{QaPlatform, QaVerdict};
use crate::resilience::jittered_backoff_for_attempt;
use crate::state::{ConnectionState, DeskState, apply_domain_event};
use crate::types::{HostMode, RawEventEnvelope, ResyncReason, WsClientMessage, WsServerMessage};

/// Tuning options for the `/ws` realtime loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealtimeOptions {
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub agent_events: Option<bool>,
    pub heartbeat_interval: Duration,
}

impl Default for RealtimeOptions {
    fn default() -> Self {
        Self {
            initial_backoff: Duration::from_millis(250),
            max_backoff: Duration::from_secs(10),
            agent_events: None,
            heartbeat_interval: Duration::from_secs(5),
        }
    }
}

impl RealtimeOptions {
    /// Computes deterministic SplitMix64 jittered reconnect delay for the given attempt and seed.
    pub fn reconnect_backoff(&self, attempt: u32, seed: u64) -> Duration {
        jittered_backoff_for_attempt(attempt, self.initial_backoff, self.max_backoff, seed)
    }
}

/// Discrete notification emitted when `/ws` state changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeNotice {
    SnapshotLoaded {
        seq: u64,
    },
    EventsApplied {
        last_seq: u64,
        count: usize,
    },
    SessionTranscriptChanged {
        session_id: String,
    },
    InboxUpdated {
        open_count: usize,
    },
    Resynced {
        reason: ResyncReason,
        seq: u64,
    },
    RunnerUpdated,
    BotGenUiBlock {
        bot_id: String,
        block_id: String,
    },
    BotChatDelta {
        bot_id: String,
        conversation_id: Option<String>,
        message_id: String,
        seq: u64,
        delta: String,
    },
    BotChatDone {
        bot_id: String,
        conversation_id: Option<String>,
        message_id: String,
        seq: u64,
        content: String,
        status_code: Option<String>,
    },
    BotChatUpdated {
        bot_id: String,
        conversation_id: Option<String>,
        event_type: String,
    },
    BotBrowserStep(BotBrowserStepEvent),
    BotBrowserScreenshot(BotBrowserScreenshotEvent),
    BotBrowserWall(BotBrowserWallEvent),
    QaResult {
        request_id: String,
        project_id: Option<String>,
        af_run: String,
        card_key: Option<String>,
        platform: QaPlatform,
        attempt: u32,
        status: QaVerdict,
        code: Option<String>,
        failed_step: Option<String>,
        evidence_path: Option<String>,
    },
    HostModeChanged {
        mode: HostMode,
        instance_id: Option<String>,
    },
    ProviderFailover(ProviderFailoverEvent),
    HeartbeatAck,
    HeartbeatMissed,
    ConnectionChanged(ConnectionState),
    ServerError {
        code: Option<String>,
        message: String,
    },
}

/// Handle controlling a running `/ws` synchronization task.
#[derive(Debug)]
pub struct RealtimeHandle {
    state_rx: watch::Receiver<DeskState>,
    notice_tx: broadcast::Sender<RealtimeNotice>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl RealtimeHandle {
    /// Returns a clone of the latest state receiver.
    pub fn state(&self) -> watch::Receiver<DeskState> {
        self.state_rx.clone()
    }

    /// Subscribes to discrete realtime lifecycle notifications.
    pub fn subscribe_notices(&self) -> broadcast::Receiver<RealtimeNotice> {
        self.notice_tx.subscribe()
    }

    /// Stops the background `/ws` loop cleanly.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for RealtimeHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// WebSocket state synchronization client for `/api/snapshot` + `/ws`.
#[derive(Debug, Clone)]
pub struct RealtimeClient {
    client: DeskClient,
    options: RealtimeOptions,
}

impl RealtimeClient {
    /// Creates a realtime client with default reconnect options.
    pub fn new(client: DeskClient) -> Self {
        Self::with_options(client, RealtimeOptions::default())
    }

    /// Creates a realtime client with custom reconnect and subscription options.
    pub fn with_options(client: DeskClient, options: RealtimeOptions) -> Self {
        Self { client, options }
    }

    /// Fetches the initial `GET /api/snapshot` and spawns the `/ws` sync loop.
    pub async fn start(&self) -> Result<RealtimeHandle, DeskError> {
        let initial = self.client.get_snapshot().await?;
        let initial_seq = initial.seq;
        let initial_inbox = initial.inbox.clone();
        let initial_state = DeskState {
            snapshot: Some(initial),
            inbox: initial_inbox,
            last_seq: initial_seq,
            connection: ConnectionState::Connecting,
            resync_count: 0,
            last_error: None,
        };

        let (state_tx, state_rx) = watch::channel(initial_state);
        let (notice_tx, _) = broadcast::channel(1024);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let _ = notice_tx.send(RealtimeNotice::SnapshotLoaded { seq: initial_seq });

        let jitter_seed = initial_jitter_seed(self.client.config().base_url().as_str());
        let runner = RealtimeLoop {
            client: self.client.clone(),
            options: self.options,
            jitter_seed,
            state_tx,
            notice_tx: notice_tx.clone(),
            shutdown_rx,
        };
        let task = tokio::spawn(runner.run());

        Ok(RealtimeHandle {
            state_rx,
            notice_tx,
            shutdown_tx,
            task: Some(task),
        })
    }
}

struct RealtimeLoop {
    client: DeskClient,
    options: RealtimeOptions,
    jitter_seed: u64,
    state_tx: watch::Sender<DeskState>,
    notice_tx: broadcast::Sender<RealtimeNotice>,
    shutdown_rx: watch::Receiver<bool>,
}

impl RealtimeLoop {
    async fn run(mut self) {
        let mut attempt: u32 = 0;

        loop {
            if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                break;
            }

            self.set_connection(ConnectionState::Connecting);
            let connected = self.run_single_connection().await;
            if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                break;
            }

            if connected {
                attempt = 0;
            }
            self.set_connection(ConnectionState::Disconnected);

            let backoff = self.options.reconnect_backoff(attempt, self.jitter_seed);
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = self.shutdown_rx.changed() => {
                    if *self.shutdown_rx.borrow() {
                        break;
                    }
                }
            }
            attempt = attempt.saturating_add(1);
        }

        self.set_connection(ConnectionState::Disconnected);
    }

    async fn run_single_connection(&mut self) -> bool {
        let request = match self.client.build_ws_request("/ws") {
            Ok(req) => req,
            Err(err) => {
                self.set_error(err.to_string());
                return false;
            }
        };

        let (ws_stream, _) = match connect_async(request).await {
            Ok(conn) => conn,
            Err(err) => {
                self.set_error(err.to_string());
                return false;
            }
        };

        let (mut write, mut read) = ws_stream.split();
        let mut subscribed = false;
        let mut heartbeat_ticker = tokio::time::interval(self.options.heartbeat_interval);
        heartbeat_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat_ticker.tick().await;
        let mut ping_seq: u64 = 0;
        let mut pending_ping_id: Option<String> = None;

        loop {
            if self.client.gate().is_revoked() {
                let _ = write.send(Message::Close(None)).await;
                return false;
            }
            let incoming = tokio::select! {
                msg = read.next() => msg,
                _ = heartbeat_ticker.tick() => {
                    if subscribed {
                        if pending_ping_id.is_some() {
                            let _ = self.notice_tx.send(RealtimeNotice::HeartbeatMissed);
                        }
                        ping_seq += 1;
                        let id = format!("hb-{ping_seq}");
                        let ping = WsClientMessage::Ping { id: id.clone() };
                        if let Ok(payload) = serde_json::to_string(&ping) {
                            if write.send(Message::Text(payload.into())).await.is_err() {
                                return subscribed;
                            }
                            pending_ping_id = Some(id);
                        }
                    }
                    continue;
                }
                _ = self.shutdown_rx.changed() => {
                    if *self.shutdown_rx.borrow() {
                        let _ = write.send(Message::Close(None)).await;
                        return true;
                    }
                    continue;
                }
            };

            let Some(frame) = incoming else {
                return subscribed;
            };

            let message = match frame {
                Ok(msg) => msg,
                Err(err) => {
                    self.set_error(err.to_string());
                    return subscribed;
                }
            };

            match message {
                Message::Text(text) => {
                    let Ok(parsed) = serde_json::from_str::<WsServerMessage>(text.as_str()) else {
                        continue;
                    };
                    if let WsServerMessage::Pong { id } = &parsed {
                        if pending_ping_id.as_deref() == Some(id.as_str()) {
                            pending_ping_id = None;
                        }
                        let _ = self.notice_tx.send(RealtimeNotice::HeartbeatAck);
                        continue;
                    }
                    if let Err(err) = self
                        .handle_server_message(parsed, &mut write, &mut subscribed)
                        .await
                    {
                        self.set_error(err.to_string());
                        return subscribed;
                    }
                }
                Message::Ping(payload) => {
                    if write.send(Message::Pong(payload)).await.is_err() {
                        return subscribed;
                    }
                }
                Message::Close(_) => return subscribed,
                _ => {}
            }
        }
    }

    async fn handle_server_message<S>(
        &mut self,
        msg: WsServerMessage,
        write: &mut S,
        subscribed: &mut bool,
    ) -> Result<(), DeskError>
    where
        S: futures_util::Sink<Message> + Unpin,
        S::Error: std::fmt::Display,
    {
        match msg {
            WsServerMessage::Hello { .. } => {
                self.set_connection(ConnectionState::Open);
                let from_seq = self.state_tx.borrow().last_seq;
                self.send_subscribe(write, from_seq).await?;
                *subscribed = true;
            }
            WsServerMessage::Events { events } => {
                let count = events.len();
                let mut next_last_seq = self.state_tx.borrow().last_seq;
                let mut changed_sessions = BTreeSet::new();
                let mut inbox_changed = false;
                let mut open_inbox_count = 0usize;
                let mut extra_notices: Vec<RealtimeNotice> = Vec::new();
                self.state_tx.send_modify(|state| {
                    for raw in &events {
                        state.last_seq = state.last_seq.max(raw.seq);
                        if let Some(session_id) = transcript_session_id(raw) {
                            changed_sessions.insert(session_id.to_string());
                        }
                        if let Some(snapshot) = state.snapshot.as_mut() {
                            apply_domain_event(snapshot, raw);
                        }
                        if let Some(notice) = parse_qa_or_host_event(raw) {
                            extra_notices.push(notice);
                        }
                        if matches!(
                            raw.event_type.as_str(),
                            "inbox.created" | "inbox.updated" | "project.rekeyed"
                        ) {
                            inbox_changed = true;
                        }
                    }
                    if inbox_changed && let Some(snapshot) = state.snapshot.as_ref() {
                        state.inbox = snapshot.inbox.clone();
                        open_inbox_count = state
                            .inbox
                            .iter()
                            .filter(|item| item.status == crate::inbox::InboxItemStatus::Open)
                            .count();
                    }
                    next_last_seq = state.last_seq;
                });
                let _ = self.notice_tx.send(RealtimeNotice::EventsApplied {
                    last_seq: next_last_seq,
                    count,
                });
                for notice in extra_notices {
                    let _ = self.notice_tx.send(notice);
                }
                for session_id in changed_sessions {
                    let _ = self
                        .notice_tx
                        .send(RealtimeNotice::SessionTranscriptChanged { session_id });
                }
                if inbox_changed {
                    let _ = self.notice_tx.send(RealtimeNotice::InboxUpdated {
                        open_count: open_inbox_count,
                    });
                }
            }
            WsServerMessage::Resync { reason, .. } => {
                let snap = self.client.get_snapshot().await?;
                let next_seq = snap.seq;
                let next_inbox = snap.inbox.clone();
                let open_inbox_count = next_inbox
                    .iter()
                    .filter(|item| item.status == crate::inbox::InboxItemStatus::Open)
                    .count();
                let mut effective_seq = next_seq;
                self.state_tx.send_modify(|state| {
                    state.resync_count += 1;
                    effective_seq = if reason == ResyncReason::ServerRestarted {
                        next_seq
                    } else {
                        state.last_seq.max(next_seq)
                    };
                    state.last_seq = effective_seq;
                    state.inbox = next_inbox;
                    state.snapshot = Some(snap);
                    state.last_error = None;
                });
                self.send_subscribe(write, effective_seq).await?;
                let _ = self.notice_tx.send(RealtimeNotice::Resynced {
                    reason,
                    seq: effective_seq,
                });
                let _ = self.notice_tx.send(RealtimeNotice::InboxUpdated {
                    open_count: open_inbox_count,
                });
            }
            WsServerMessage::Runner { runner, runners } => {
                self.state_tx.send_modify(|state| {
                    if let Some(snapshot) = state.snapshot.as_mut() {
                        snapshot.runner = runner;
                        if let Some(all_runners) = runners {
                            snapshot.runners = all_runners;
                        }
                    }
                });
                let _ = self.notice_tx.send(RealtimeNotice::RunnerUpdated);
            }
            WsServerMessage::Inbox {
                items,
                af_inbox_version,
            } => {
                let open_count = items
                    .iter()
                    .filter(|item| item.status == crate::inbox::InboxItemStatus::Open)
                    .count();
                self.state_tx.send_modify(|state| {
                    state.inbox = items.clone();
                    if let Some(snapshot) = state.snapshot.as_mut() {
                        snapshot.inbox = items;
                        if af_inbox_version.is_some() {
                            snapshot.af_inbox_version = af_inbox_version;
                        }
                    }
                });
                let _ = self
                    .notice_tx
                    .send(RealtimeNotice::InboxUpdated { open_count });
            }
            WsServerMessage::Error { error } => {
                self.set_error(error.message.clone());
                let _ = self.notice_tx.send(RealtimeNotice::ServerError {
                    code: error.code,
                    message: error.message,
                });
            }
            WsServerMessage::BotEvent { event } => {
                if let Some(genui_event) = crate::genui::parse_bot_genui_ws_event(&event) {
                    let _ = self.notice_tx.send(RealtimeNotice::BotGenUiBlock {
                        bot_id: genui_event.bot_id,
                        block_id: genui_event.block_id,
                    });
                } else if let Some(notice) = parse_bot_browser_ws_event(&event) {
                    let _ = self.notice_tx.send(notice);
                } else if let Some(notice) = parse_bot_chat_stream_ws_event(&event) {
                    let _ = self.notice_tx.send(notice);
                } else if let Some((bot_id, conversation_id, event_type)) =
                    parse_bot_chat_ws_event(&event)
                {
                    let _ = self.notice_tx.send(RealtimeNotice::BotChatUpdated {
                        bot_id,
                        conversation_id,
                        event_type,
                    });
                }
            }
            WsServerMessage::Update { .. }
            | WsServerMessage::Pong { .. }
            | WsServerMessage::Unknown => {}
        }
        Ok(())
    }

    async fn send_subscribe<S>(&self, write: &mut S, from_seq: u64) -> Result<(), DeskError>
    where
        S: futures_util::Sink<Message> + Unpin,
        S::Error: std::fmt::Display,
    {
        let subscribe = WsClientMessage::Subscribe {
            from_seq,
            session_ids: None,
            agent_events: self.options.agent_events,
        };
        let payload = serde_json::to_string(&subscribe)?;
        write
            .send(Message::Text(payload.into()))
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))
    }

    fn set_connection(&self, next: ConnectionState) {
        let mut changed = false;
        self.state_tx.send_if_modified(|state| {
            if state.connection == next {
                return false;
            }
            state.connection = next;
            if next == ConnectionState::Open {
                state.last_error = None;
            }
            changed = true;
            true
        });
        if changed {
            let _ = self.notice_tx.send(RealtimeNotice::ConnectionChanged(next));
        }
    }

    fn set_error(&self, message: String) {
        self.state_tx.send_modify(|state| {
            state.last_error = Some(message);
        });
    }
}

fn transcript_session_id(raw: &RawEventEnvelope) -> Option<&str> {
    let ty = raw.event_type.as_str();
    let is_transcript_event = ty.starts_with("agent.turn.")
        || ty.starts_with("agent.item.")
        || ty.starts_with("agent.thread.")
        || ty.starts_with("agent.session.")
        || ty == "session.updated"
        || ty == "session.created";
    if !is_transcript_event {
        return None;
    }
    raw.session_id.as_deref().or_else(|| {
        raw.payload
            .get("session")
            .and_then(|s| s.get("id"))
            .and_then(Value::as_str)
    })
}

fn parse_bot_browser_ws_event(event: &Value) -> Option<RealtimeNotice> {
    let event_type = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)?;
    let payload = event.get("payload").unwrap_or(event).clone();
    match event_type {
        "bot.browser.step" => serde_json::from_value::<BotBrowserStepEvent>(payload)
            .ok()
            .map(RealtimeNotice::BotBrowserStep),
        "bot.browser.screenshot" => serde_json::from_value::<BotBrowserScreenshotEvent>(payload)
            .ok()
            .map(RealtimeNotice::BotBrowserScreenshot),
        "bot.browser.wall" => serde_json::from_value::<BotBrowserWallEvent>(payload)
            .ok()
            .map(RealtimeNotice::BotBrowserWall),
        _ => None,
    }
}

fn parse_bot_chat_stream_ws_event(event: &Value) -> Option<RealtimeNotice> {
    let event_type = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)?;
    if event_type != "bot.chat.delta" && event_type != "bot.chat.done" {
        return None;
    }
    let payload = event.get("payload").unwrap_or(event);
    let bot_id = payload
        .get("botId")
        .or_else(|| payload.get("bot_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let message_id = payload
        .get("messageId")
        .or_else(|| payload.get("message_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let conversation_id = payload
        .get("conversationId")
        .or_else(|| payload.get("conversation_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let seq = payload
        .get("seq")
        .or_else(|| payload.get("sequence"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if event_type == "bot.chat.delta" {
        let delta = payload
            .get("delta")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        return Some(RealtimeNotice::BotChatDelta {
            bot_id,
            conversation_id,
            message_id,
            seq,
            delta,
        });
    }
    let content = payload
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let status_code = payload
        .get("statusCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(RealtimeNotice::BotChatDone {
        bot_id,
        conversation_id,
        message_id,
        seq,
        content,
        status_code,
    })
}

fn parse_bot_chat_ws_event(event: &Value) -> Option<(String, Option<String>, String)> {
    let event_type = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let is_chat_or_run = event_type.starts_with("bot.chat.")
        || event_type.starts_with("bot.run.")
        || event_type.starts_with("bot.approval_")
        || event_type.starts_with("bot.approval.");
    if !is_chat_or_run {
        return None;
    }
    let bot_id = event
        .get("botId")
        .or_else(|| event.get("bot_id"))
        .or_else(|| event.get("payload").and_then(|p| p.get("botId")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let conversation_id = event
        .get("conversationId")
        .or_else(|| event.get("conversation_id"))
        .or_else(|| event.get("payload").and_then(|p| p.get("conversationId")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((bot_id, conversation_id, event_type.to_string()))
}

fn parse_qa_or_host_event(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    match raw.event_type.as_str() {
        "qa.result" => {
            let p = &raw.payload;
            let request_id = p.get("requestId").and_then(Value::as_str)?.to_string();
            let af_run = p.get("afRun").and_then(Value::as_str)?.to_string();
            let platform: QaPlatform =
                serde_json::from_value(p.get("platform")?.clone()).ok()?;
            let attempt = p.get("attempt").and_then(Value::as_u64)? as u32;
            let status: QaVerdict = serde_json::from_value(p.get("status")?.clone()).ok()?;
            Some(RealtimeNotice::QaResult {
                request_id,
                project_id: p
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                af_run,
                card_key: p
                    .get("cardKey")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                platform,
                attempt,
                status,
                code: p.get("code").and_then(Value::as_str).map(str::to_string),
                failed_step: p
                    .get("failedStep")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                evidence_path: p
                    .get("evidencePath")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        }
        "host.mode_changed" => {
            let mode: HostMode =
                serde_json::from_value(raw.payload.get("mode")?.clone()).ok()?;
            let instance_id = raw
                .payload
                .get("instanceId")
                .and_then(Value::as_str)
                .map(str::to_string);
            Some(RealtimeNotice::HostModeChanged { mode, instance_id })
        }
        "provider.failover" => {
            parse_provider_failover_event(raw).map(RealtimeNotice::ProviderFailover)
        }
        _ => None,
    }
}

fn initial_jitter_seed(base_url: &str) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    sha256_u64(base_url.as_bytes()) ^ nanos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_backoff_uses_splitmix_jitter_within_bounds() {
        let opts = RealtimeOptions::default();
        let d0 = opts.reconnect_backoff(0, 77);
        assert!(d0 >= Duration::from_millis(125) && d0 <= opts.initial_backoff);

        let d4 = opts.reconnect_backoff(4, 77);
        assert!(d4 >= Duration::from_secs(2) && d4 <= Duration::from_secs(4));

        let d_cap = opts.reconnect_backoff(16, 77);
        assert!(d_cap >= Duration::from_secs(5) && d_cap <= opts.max_backoff);
    }

    #[test]
    fn parses_bot_browser_ws_notices() {
        let step_ev = serde_json::json!({
            "type": "bot.browser.step",
            "payload": {
                "botId": "bot_1",
                "runId": "run_1",
                "stepId": "step_1",
                "kind": "open",
                "url": "https://example.com/",
                "origin": "https://example.com",
                "title": "Example",
                "status": "succeeded",
                "at": "2026-11-27T00:00:00Z"
            }
        });
        assert!(matches!(
            parse_bot_browser_ws_event(&step_ev),
            Some(RealtimeNotice::BotBrowserStep(ev)) if ev.bot_id == "bot_1" && ev.kind == "open"
        ));

        let wall_ev = serde_json::json!({
            "type": "bot.browser.wall",
            "payload": {
                "botId": "bot_1",
                "wallKind": "captcha",
                "url": "https://example.com/check",
                "origin": "https://example.com",
                "siteEtld1": "example.com",
                "signal": "turnstile",
                "message": "Human check required",
                "at": "2026-11-27T00:00:00Z"
            }
        });
        assert!(matches!(
            parse_bot_browser_ws_event(&wall_ev),
            Some(RealtimeNotice::BotBrowserWall(w)) if w.wall_kind == "captcha"
        ));
    }
}
