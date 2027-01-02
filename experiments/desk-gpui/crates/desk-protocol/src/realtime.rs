use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::{BotBrowserScreenshotEvent, BotBrowserStepEvent, BotBrowserWallEvent};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use crate::client::DeskClient;
use crate::config::SessionGate;
use crate::digest::sha256_u64;
use crate::error::DeskError;
use crate::provider_accounts::{ProviderFailoverEvent, parse_provider_failover_event};
use crate::qa::{QaPlatform, QaVerdict};
use crate::remote_continuity_lifecycle::{
    BackgroundReturnOutcome, NetworkChangeLifecycleOutcome, RemoteContinuityLifecycle,
    RemoteContinuityLifecycleSnapshot, RemoteNetworkLifecycleKind,
};
use crate::resilience::jittered_backoff_for_attempt;
use crate::rooms::{RoomMemberRef, RoomMessage};
use crate::state::{AppliedEvent, ConnectionState, DeskState, apply_domain_event};
use crate::types::{
    HostMode, RawEventEnvelope, ResyncReason, Snapshot, WsClientMessage, WsServerMessage,
};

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLimitReachedNotice {
    pub session_id: String,
    pub project_id: Option<String>,
    pub provider: String,
    pub model: Option<String>,
    pub role: String,
    pub message: String,
    pub resets_at: Option<String>,
    pub last_prompt: String,
}

/// Discrete notification emitted when `/ws` state changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotChatPhase {
    Pending,
    WaitingWorkspace,
    Pass1,
    Pass2,
    Single,
    Done,
    Failed,
    Unknown,
}

impl BotChatPhase {
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }

    pub const fn to_message_phase(self) -> crate::bots::BotMessagePhase {
        match self {
            Self::Pending | Self::WaitingWorkspace => crate::bots::BotMessagePhase::Pending,
            Self::Pass1 => crate::bots::BotMessagePhase::Pass1,
            Self::Pass2 => crate::bots::BotMessagePhase::Pass2,
            Self::Done => crate::bots::BotMessagePhase::Done,
            Self::Failed => crate::bots::BotMessagePhase::Failed,
            Self::Single | Self::Unknown => crate::bots::BotMessagePhase::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotChatProgress {
    pub message_id: String,
    pub phase: BotChatPhase,
    pub is_final: Option<bool>,
    pub label: Option<String>,
    pub heartbeat: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomProgressEvent {
    pub room_id: String,
    #[serde(default)]
    pub chain_id: Option<String>,
    pub bot_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub hop: Option<u32>,
    #[serde(default)]
    pub max_hops: Option<u32>,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub heartbeat: bool,
    #[serde(default)]
    pub has_output: bool,
}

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
    SessionFlowUpdated {
        session_id: String,
    },
    SessionArtifactCreated {
        session_id: Option<String>,
    },
    SessionTurnProgress {
        session_id: String,
        turn_id: String,
        label: String,
        phase: Option<String>,
        heartbeat: bool,
    },
    SessionTurnFailed {
        session_id: String,
        turn_id: Option<String>,
        error_code: Option<String>,
        error_message: Option<String>,
    },
    InboxUpdated {
        open_count: usize,
    },
    Resynced {
        reason: ResyncReason,
        seq: u64,
    },
    RunnerUpdated,
    ProviderLimitReached(ProviderLimitReachedNotice),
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
    BotChatProgress {
        bot_id: String,
        conversation_id: Option<String>,
        message_id: String,
        phase: BotChatPhase,
        label: String,
        heartbeat: bool,
    },
    BotPageUpdated {
        bot_id: String,
        page_id: String,
        revoked: bool,
    },
    BotChatUpdated {
        bot_id: String,
        conversation_id: Option<String>,
        event_type: String,
        progress: Option<BotChatProgress>,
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
    QaMobileActivity {
        platform: Option<String>,
        device_id: Option<String>,
        action: Option<String>,
    },
    HostModeChanged {
        mode: HostMode,
        instance_id: Option<String>,
    },
    ProviderFailover(ProviderFailoverEvent),
    SessionsAutoRetryChanged,
    PersonalStyleChanged,
    PersonalAccessRevoked,
    PersonalCapabilityChanged,
    ProvidersUpdated {
        provider: Option<String>,
        reason: Option<String>,
    },
    ScheduleUpdated {
        action: Option<String>,
        bot_id: Option<String>,
        routine_id: Option<String>,
    },
    AfCompositionsUpdated {
        project_id: Option<String>,
        composition_id: Option<String>,
        action: Option<String>,
    },
    SessionUpdated {
        session_id: String,
    },
    SessionArchived {
        session_id: String,
        project_id: Option<String>,
    },
    SessionDeleted {
        session_id: String,
        project_id: Option<String>,
    },
    SessionToolApprovalUpdated {
        session_id: String,
        approval_id: Option<String>,
        event_type: String,
        security_warning: Option<String>,
    },
    SessionSecretRequestUpdated {
        session_id: String,
        request_id: Option<String>,
        status: crate::secret_requests::SecretRequestStatus,
    },
    SessionQueueUpdated {
        session_id: String,
        message_id: Option<String>,
        event_type: String,
        reason: Option<String>,
    },
    ProjectRemoved {
        project_id: String,
    },
    BotsEstopUpdated {
        active: Option<bool>,
    },
    BotsUpdated {
        bot_id: Option<String>,
        event_type: String,
    },
    BotApprovalsUpdated {
        bot_id: Option<String>,
        event_type: String,
    },
    BotMemoryUpdated {
        bot_id: String,
        event_type: String,
    },
    SwarmBatchUpdated(crate::orchestration::SwarmBatchRealtimeEvent),
    WorkTasksUpdated(crate::pm_work_tasks::WorkTasksRealtimeEvent),
    SessionSchedulesUpdated(crate::session_schedules::SessionSchedulesRealtimeEvent),
    SessionAgentsUpdated(crate::session_agents::SessionAgentsRealtimeEvent),
    FactoryChanged {
        project_id: String,
    },
    FactoryStopChanged,
    AutomationsUpdated {
        automation_id: Option<String>,
        event_type: String,
    },
    ConnectorsUpdated {
        connector_id: Option<String>,
        event_type: String,
    },
    WorkflowUpdated {
        bot_id: Option<String>,
        workflow_id: Option<String>,
        run_id: Option<String>,
        event_type: String,
    },
    WorkflowTrialUpdated(crate::workflows::WorkflowTrialUpdatedPayload),
    RoomMessage {
        room_id: String,
        chain_id: Option<String>,
        state: Option<String>,
        turn_seq: Option<i64>,
        message: Option<Box<RoomMessage>>,
    },
    RoomUpdated {
        room_id: String,
        event_type: String,
        name: Option<String>,
        mode: Option<String>,
        state: Option<String>,
        turn_owner: Option<String>,
        turn_seq: Option<i64>,
        hop_count: Option<u32>,
        max_hops: Option<u32>,
        active_chain_id: Option<String>,
        halt_reason: Option<String>,
        members: Option<Vec<RoomMemberRef>>,
    },
    RoomProgress(RoomProgressEvent),
    HeartbeatAck,
    HeartbeatMissed,
    ConnectionBound,
    ConnectionChanged(ConnectionState),
    ServerError {
        code: Option<String>,
        message: String,
    },
}

/// Handle controlling a running `/ws` synchronization task.
#[derive(Debug)]
pub struct RealtimeHandle {
    state_tx: watch::Sender<DeskState>,
    state_rx: watch::Receiver<DeskState>,
    notice_tx: broadcast::Sender<RealtimeNotice>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
    client: DeskClient,
    gate: SessionGate,
    snapshot_epoch: Arc<AtomicU64>,
    applied_capabilities_epoch: Arc<AtomicU64>,
    continuity: Arc<Mutex<RemoteContinuityLifecycle>>,
}

impl RealtimeHandle {
    /// Returns a clone of the latest state receiver.
    pub fn state(&self) -> watch::Receiver<DeskState> {
        self.state_rx.clone()
    }

    pub fn same_connection(&self, gate: &SessionGate) -> bool {
        self.gate.same_connection(gate)
    }

    pub fn begin_snapshot_fetch(&self) -> u64 {
        self.snapshot_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Merges a freshly fetched HTTP snapshot into the live state channel without regressing newer WS sequence numbers.
    pub fn replace_snapshot(&self, snapshot: Snapshot) -> DeskState {
        let epoch = self.begin_snapshot_fetch();
        self.replace_snapshot_for_epoch(epoch, snapshot)
    }

    pub fn replace_snapshot_for_epoch(&self, epoch: u64, snapshot: Snapshot) -> DeskState {
        let mut applied_caps = None;
        let mut should_update_caps = false;
        self.state_tx.send_modify(|state| {
            let prev = self.applied_capabilities_epoch.load(Ordering::Acquire);
            let apply_caps = epoch >= prev;
            if apply_caps {
                self.applied_capabilities_epoch
                    .store(epoch, Ordering::Release);
                should_update_caps = true;
                applied_caps = snapshot.capabilities.clone();
            }
            if snapshot.seq >= state.last_seq {
                let preserved_caps = (!apply_caps)
                    .then(|| {
                        state
                            .snapshot
                            .as_ref()
                            .and_then(|cur| cur.capabilities.clone())
                    })
                    .flatten();
                let mut next = snapshot;
                if !apply_caps {
                    next.capabilities = preserved_caps;
                }
                state.last_seq = next.seq;
                state.inbox = next.inbox.clone();
                state.snapshot = Some(next);
            } else if let Some(current) = state.snapshot.as_mut() {
                current.runner = snapshot.runner;
                current.runners = snapshot.runners;
                if apply_caps {
                    current.capabilities = snapshot.capabilities;
                }
            }
        });
        if should_update_caps && let Ok(mut c) = self.continuity.lock() {
            c.update_availability(None, Some(applied_caps.as_ref()), None);
        }
        self.state_rx.borrow().clone()
    }

    /// Subscribes to discrete realtime lifecycle notifications.
    pub fn subscribe_notices(&self) -> broadcast::Receiver<RealtimeNotice> {
        self.notice_tx.subscribe()
    }

    pub fn is_encrypted_remote_exposed(&self) -> bool {
        self.continuity
            .lock()
            .map(|c| c.can_expose_encrypted_remote())
            .unwrap_or(false)
    }

    pub fn continuity_snapshot(&self) -> Option<RemoteContinuityLifecycleSnapshot> {
        self.continuity.lock().ok().map(|c| c.snapshot())
    }

    pub fn on_network_changed(
        &self,
        kind: RemoteNetworkLifecycleKind,
    ) -> Option<NetworkChangeLifecycleOutcome> {
        self.continuity
            .lock()
            .ok()
            .map(|mut c| c.on_network_changed(kind))
    }

    pub fn on_background_return(&self) -> Option<BackgroundReturnOutcome> {
        self.continuity
            .lock()
            .ok()
            .map(|mut c| c.on_background_return())
    }

    /// Stops the background `/ws` loop cleanly.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        self.client.clear_ws_connection_id();
    }
}

impl Drop for RealtimeHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.client.clear_ws_connection_id();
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
        let snapshot_epoch = Arc::new(AtomicU64::new(0));
        let applied_capabilities_epoch = Arc::new(AtomicU64::new(0));
        let mut initial_continuity = RemoteContinuityLifecycle::disabled(Some(
            self.client.config().base_url().as_str().to_string(),
        ));
        initial_continuity.update_availability(
            None,
            Some(
                state_rx
                    .borrow()
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.capabilities.as_ref()),
            ),
            None,
        );
        let continuity = Arc::new(Mutex::new(initial_continuity));
        let runner = RealtimeLoop {
            client: self.client.clone(),
            options: self.options,
            jitter_seed,
            state_tx: state_tx.clone(),
            notice_tx: notice_tx.clone(),
            shutdown_rx,
            snapshot_epoch: Arc::clone(&snapshot_epoch),
            applied_capabilities_epoch: Arc::clone(&applied_capabilities_epoch),
            continuity: Arc::clone(&continuity),
        };
        let task = tokio::spawn(runner.run());

        Ok(RealtimeHandle {
            state_tx,
            state_rx,
            notice_tx,
            shutdown_tx,
            task: Some(task),
            client: self.client.clone(),
            gate: self.client.gate().clone(),
            snapshot_epoch,
            applied_capabilities_epoch,
            continuity,
        })
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

struct RealtimeLoop {
    client: DeskClient,
    options: RealtimeOptions,
    jitter_seed: u64,
    state_tx: watch::Sender<DeskState>,
    notice_tx: broadcast::Sender<RealtimeNotice>,
    shutdown_rx: watch::Receiver<bool>,
    snapshot_epoch: Arc<AtomicU64>,
    applied_capabilities_epoch: Arc<AtomicU64>,
    continuity: Arc<Mutex<RemoteContinuityLifecycle>>,
}

impl RealtimeLoop {
    async fn run(mut self) {
        let mut attempt: u32 = 0;

        loop {
            if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                if self.client.gate().is_revoked()
                    && let Ok(mut c) = self.continuity.lock()
                {
                    c.on_permission_revoked(now_unix_ms());
                }
                break;
            }

            self.client.clear_ws_connection_id();
            self.set_connection(ConnectionState::Connecting);
            let connected = self.run_single_connection().await;
            self.client.clear_ws_connection_id();
            if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                if self.client.gate().is_revoked()
                    && let Ok(mut c) = self.continuity.lock()
                {
                    c.on_permission_revoked(now_unix_ms());
                }
                break;
            }

            if connected {
                attempt = 0;
            }
            if let Ok(mut c) = self.continuity.lock() {
                c.on_relay_disconnected(now_unix_ms());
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

        self.client.clear_ws_connection_id();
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
        let mut heartbeat_deadline = tokio::time::Instant::now() + self.options.heartbeat_interval;
        let mut ping_seq: u64 = 0;
        let mut pending_ping_id: Option<String> = None;
        let mut missed_heartbeats: u32 = 0;

        loop {
            if self.client.gate().is_revoked() {
                let _ = write.send(Message::Close(None)).await;
                return false;
            }
            let incoming = tokio::select! {
                msg = read.next() => msg,
                _ = tokio::time::sleep_until(heartbeat_deadline) => {
                    heartbeat_deadline = tokio::time::Instant::now() + self.options.heartbeat_interval;
                    if subscribed {
                        if pending_ping_id.is_some() {
                            missed_heartbeats = missed_heartbeats.saturating_add(1);
                            let _ = self.notice_tx.send(RealtimeNotice::HeartbeatMissed);
                            if missed_heartbeats >= 2 {
                                let _ = tokio::time::timeout(
                                    Duration::from_secs(2),
                                    write.send(Message::Close(None)),
                                )
                                .await;
                                self.set_error("realtime heartbeat timeout".to_string());
                                return subscribed;
                            }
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

            if !matches!(message, Message::Close(_)) {
                heartbeat_deadline = tokio::time::Instant::now() + self.options.heartbeat_interval;
            }

            match message {
                Message::Text(text) => {
                    let Ok(parsed) = serde_json::from_str::<WsServerMessage>(text.as_str()) else {
                        continue;
                    };
                    if let WsServerMessage::Pong { id } = &parsed {
                        if pending_ping_id.as_deref() == Some(id.as_str()) {
                            pending_ping_id = None;
                        }
                        missed_heartbeats = 0;
                        let _ = self.notice_tx.send(RealtimeNotice::HeartbeatAck);
                        continue;
                    }
                    let acked_pending = pending_ping_id.take().is_some() || missed_heartbeats > 0;
                    missed_heartbeats = 0;
                    if acked_pending {
                        let _ = self.notice_tx.send(RealtimeNotice::HeartbeatAck);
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
            WsServerMessage::Hello { connection_id, .. } => {
                if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                    self.client.clear_ws_connection_id();
                    return Ok(());
                }
                let bound = self.client.set_ws_connection_id(connection_id.as_deref());
                if *self.shutdown_rx.borrow() || self.client.gate().is_revoked() {
                    self.client.clear_ws_connection_id();
                    return Ok(());
                }
                self.set_connection(ConnectionState::Open);
                if let Ok(mut c) = self.continuity.lock() {
                    c.on_relay_connected();
                }
                let from_seq = self.state_tx.borrow().last_seq;
                self.send_subscribe(write, from_seq).await?;
                *subscribed = true;
                if bound {
                    let _ = self.notice_tx.send(RealtimeNotice::ConnectionBound);
                }
            }
            WsServerMessage::Events { events } => {
                let count = events.len();
                let mut next_last_seq = self.state_tx.borrow().last_seq;
                let mut changed_sessions = BTreeSet::new();
                let mut factory_projects = BTreeSet::new();
                let mut factory_stop_changed = false;
                let mut auto_retry_changed = false;
                let mut inbox_changed = false;
                let mut open_inbox_count = 0usize;
                let mut extra_notices: Vec<RealtimeNotice> = Vec::new();
                self.state_tx.send_if_modified(|state| {
                    let mut snapshot_changed = false;
                    for raw in &events {
                        state.last_seq = state.last_seq.max(raw.seq);
                        if let Some(session_id) = transcript_session_id(raw) {
                            changed_sessions.insert(session_id.to_string());
                        }
                        if let Some(project_id) = factory_project_id(raw) {
                            factory_projects.insert(project_id.to_string());
                        }
                        if raw.event_type == "settings.updated" {
                            let prev_stop = state
                                .snapshot
                                .as_ref()
                                .map(|snapshot| factory_stop_marker(&snapshot.settings));
                            if let Some(snapshot) = state.snapshot.as_mut() {
                                snapshot_changed |=
                                    apply_domain_event(snapshot, raw) == AppliedEvent::Applied;
                            }
                            let next_stop = state
                                .snapshot
                                .as_ref()
                                .map(|snapshot| factory_stop_marker(&snapshot.settings));
                            if state.snapshot.is_none() || prev_stop != next_stop {
                                factory_stop_changed = true;
                            }
                            auto_retry_changed = true;
                        } else if let Some(snapshot) = state.snapshot.as_mut() {
                            snapshot_changed |=
                                apply_domain_event(snapshot, raw) == AppliedEvent::Applied;
                        }
                        extra_notices.extend(classify_realtime_event_notices(raw));
                        if matches!(
                            raw.event_type.as_str(),
                            "inbox.created"
                                | "inbox.updated"
                                | "inbox.retried"
                                | "project.rekeyed"
                                | "session.request.responded"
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
                    snapshot_changed || inbox_changed
                });
                if let Ok(mut c) = self.continuity.lock() {
                    c.record_read_cursor(Some(next_last_seq), None, None, true);
                }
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
                for project_id in factory_projects {
                    let _ = self
                        .notice_tx
                        .send(RealtimeNotice::FactoryChanged { project_id });
                }
                if factory_stop_changed {
                    let _ = self.notice_tx.send(RealtimeNotice::FactoryStopChanged);
                }
                if auto_retry_changed {
                    let _ = self
                        .notice_tx
                        .send(RealtimeNotice::SessionsAutoRetryChanged);
                }
                if inbox_changed {
                    let _ = self.notice_tx.send(RealtimeNotice::InboxUpdated {
                        open_count: open_inbox_count,
                    });
                }
            }
            WsServerMessage::Resync { reason, .. } => {
                let epoch = self.snapshot_epoch.fetch_add(1, Ordering::AcqRel) + 1;
                let mut snap = self.client.get_snapshot().await?;
                let next_seq = snap.seq;
                let next_inbox = snap.inbox.clone();
                let open_inbox_count = next_inbox
                    .iter()
                    .filter(|item| item.status == crate::inbox::InboxItemStatus::Open)
                    .count();
                let mut effective_seq = next_seq;
                let mut applied_caps = None;
                let mut should_update_caps = false;
                self.state_tx.send_modify(|state| {
                    let prev = self.applied_capabilities_epoch.load(Ordering::Acquire);
                    if epoch >= prev {
                        self.applied_capabilities_epoch
                            .store(epoch, Ordering::Release);
                        should_update_caps = true;
                        applied_caps = snap.capabilities.clone();
                    } else {
                        snap.capabilities = state
                            .snapshot
                            .as_ref()
                            .and_then(|cur| cur.capabilities.clone());
                    }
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
                if let Ok(mut c) = self.continuity.lock() {
                    if should_update_caps {
                        c.update_availability(None, Some(applied_caps.as_ref()), None);
                    }
                    if reason == ResyncReason::ServerRestarted {
                        c.reset_read_cursor_on_resync(effective_seq);
                    } else {
                        c.record_read_cursor(Some(effective_seq), None, None, true);
                    }
                }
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
                if matches!(
                    error.code.as_deref(),
                    Some(
                        "unauthorized"
                            | "forbidden"
                            | "readonly_forbidden"
                            | "forbidden_origin"
                            | "token_revoked"
                    )
                ) {
                    self.client.clear_ws_connection_id();
                }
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
                } else if let Some(notice) = parse_bot_chat_progress_ws_event(&event) {
                    let _ = self.notice_tx.send(notice);
                } else if let Some(notice) = parse_bot_chat_ws_event(&event) {
                    let _ = self.notice_tx.send(notice);
                } else if let Some(notice) = parse_room_ws_event(&event) {
                    let _ = self.notice_tx.send(notice);
                }
            }
            WsServerMessage::SwarmBatch {
                action,
                project_id,
                batch_id,
                plan_sha,
                state,
                at,
            } => {
                if let Some(ev) = crate::orchestration::SwarmBatchRealtimeEvent::parse_trusted(
                    &action,
                    &project_id,
                    &batch_id,
                    &plan_sha,
                    &state,
                    &at,
                ) {
                    let _ = self.notice_tx.send(RealtimeNotice::SwarmBatchUpdated(ev));
                }
            }
            WsServerMessage::WorkTasks {
                action,
                project_id,
                session_id,
                revision,
                at,
            } => {
                if let Some(ev) = crate::pm_work_tasks::WorkTasksRealtimeEvent::parse_trusted(
                    &action,
                    &project_id,
                    &session_id,
                    &revision,
                    &at,
                ) {
                    let _ = self.notice_tx.send(RealtimeNotice::WorkTasksUpdated(ev));
                }
            }
            WsServerMessage::SessionSchedules {
                action,
                project_id,
                session_id,
                revision,
                at,
            } => {
                if let Some(ev) =
                    crate::session_schedules::SessionSchedulesRealtimeEvent::parse_trusted(
                        &action,
                        project_id.as_deref(),
                        &session_id,
                        &revision,
                        &at,
                    )
                {
                    let _ = self
                        .notice_tx
                        .send(RealtimeNotice::SessionSchedulesUpdated(ev));
                }
            }
            WsServerMessage::SessionAgents {
                action,
                project_id,
                session_id,
                revision,
                at,
            } => {
                if let Some(ev) = crate::session_agents::SessionAgentsRealtimeEvent::parse_trusted(
                    &action,
                    project_id.as_deref(),
                    &session_id,
                    &revision,
                    &at,
                ) {
                    let _ = self
                        .notice_tx
                        .send(RealtimeNotice::SessionAgentsUpdated(ev));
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
            if next == ConnectionState::Disconnected {
                self.client.gate().advance_connection_cycle();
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

fn is_archived_session_payload(payload: &Value) -> bool {
    payload.get("archived").and_then(Value::as_bool) == Some(true)
        || payload
            .get("session")
            .and_then(|s| s.get("archivedAt"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

fn factory_project_id(raw: &RawEventEnvelope) -> Option<&str> {
    if !raw.event_type.starts_with("factory.") {
        return None;
    }
    raw.payload
        .get("projectId")?
        .as_str()
        .filter(|id| !id.trim().is_empty())
}

fn factory_stop_marker(settings: &Value) -> (Option<bool>, Option<u64>) {
    (
        settings
            .pointer("/factory/killSwitch")
            .and_then(Value::as_bool),
        settings
            .pointer("/factory/killSwitchRevision")
            .and_then(Value::as_u64),
    )
}

fn transcript_session_id(raw: &RawEventEnvelope) -> Option<&str> {
    let ty = raw.event_type.as_str();
    if ty == "agent.turn.progress" {
        return None;
    }
    if ty == "session.updated" && is_archived_session_payload(&raw.payload) {
        return None;
    }
    let is_transcript_event = ty.starts_with("agent.turn.")
        || ty.starts_with("agent.item.")
        || ty.starts_with("agent.thread.")
        || ty.starts_with("agent.session.")
        || ty == "session.updated"
        || ty == "session.created"
        || ty == "session.work_items.updated";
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
            .filter(|ev| !ev.bot_id.trim().is_empty() && !ev.step_id.trim().is_empty())
            .map(RealtimeNotice::BotBrowserStep),
        "bot.browser.screenshot" => serde_json::from_value::<BotBrowserScreenshotEvent>(payload)
            .ok()
            .filter(|ev| !ev.bot_id.trim().is_empty() && !ev.artifact_id.trim().is_empty())
            .map(RealtimeNotice::BotBrowserScreenshot),
        "bot.browser.wall" => serde_json::from_value::<BotBrowserWallEvent>(payload)
            .ok()
            .filter(|ev| !ev.bot_id.trim().is_empty())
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

fn parse_bot_chat_ws_event(event: &Value) -> Option<RealtimeNotice> {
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
    Some(RealtimeNotice::BotChatUpdated {
        bot_id,
        conversation_id,
        event_type: event_type.to_string(),
        progress: parse_bot_chat_progress(event_type, event.get("payload").unwrap_or(event)),
    })
}

pub fn parse_bot_chat_phase(raw: &str) -> BotChatPhase {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pending" => BotChatPhase::Pending,
        "waiting_workspace" => BotChatPhase::WaitingWorkspace,
        "pass1" => BotChatPhase::Pass1,
        "pass2" => BotChatPhase::Pass2,
        "single" => BotChatPhase::Single,
        "done" => BotChatPhase::Done,
        "failed" => BotChatPhase::Failed,
        _ => BotChatPhase::Unknown,
    }
}

fn parse_bot_chat_progress_ws_event(event: &Value) -> Option<RealtimeNotice> {
    let event_type = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)?;
    if event_type != "bot.chat.progress" {
        return None;
    }
    let payload = event.get("payload").unwrap_or(event);
    let bot_id = extract_non_empty_str(payload, &["botId", "bot_id"])
        .or_else(|| extract_non_empty_str(event, &["botId", "bot_id"]))?;
    let message_id = extract_non_empty_str(payload, &["messageId", "message_id"])?;
    let phase = payload
        .get("phase")
        .and_then(Value::as_str)
        .map(parse_bot_chat_phase)
        .unwrap_or(BotChatPhase::Unknown);
    let label = extract_non_empty_str(payload, &["label"])?;
    let conversation_id = extract_non_empty_str(payload, &["conversationId", "conversation_id"])
        .or_else(|| extract_non_empty_str(event, &["conversationId", "conversation_id"]));
    let heartbeat = payload
        .get("heartbeat")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(RealtimeNotice::BotChatProgress {
        bot_id,
        conversation_id,
        message_id,
        phase,
        label,
        heartbeat,
    })
}

fn parse_bot_chat_progress(event_type: &str, payload: &Value) -> Option<BotChatProgress> {
    if event_type != "bot.chat.message" {
        return None;
    }
    let message_id = extract_non_empty_str(payload, &["messageId", "message_id"])?;
    let phase = payload
        .get("phase")
        .and_then(Value::as_str)
        .map(parse_bot_chat_phase)
        .unwrap_or(BotChatPhase::Unknown);
    let is_final = payload
        .get("isFinal")
        .or_else(|| payload.get("is_final"))
        .and_then(Value::as_bool);
    let label = extract_non_empty_str(payload, &["label"]);
    let heartbeat = payload
        .get("heartbeat")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(BotChatProgress {
        message_id,
        phase,
        is_final,
        label,
        heartbeat,
    })
}

fn extract_non_empty_str(val: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        val.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

fn extract_session_notice_ids(raw: &RawEventEnvelope) -> Option<(String, Option<String>)> {
    let payload = &raw.payload;
    let session_id = extract_non_empty_str(payload, &["sessionId", "id"])
        .or_else(|| {
            payload
                .get("session")
                .and_then(|s| extract_non_empty_str(s, &["id"]))
        })
        .or_else(|| {
            raw.session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })?;
    let project_id = extract_non_empty_str(payload, &["projectId", "project_id"]).or_else(|| {
        payload
            .get("session")
            .and_then(|s| extract_non_empty_str(s, &["projectId", "project_id"]))
    });
    Some((session_id, project_id))
}

fn extract_archived_session_notice(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    let (session_id, project_id) = extract_session_notice_ids(raw)?;
    Some(RealtimeNotice::SessionArchived {
        session_id,
        project_id,
    })
}

fn extract_deleted_session_notice(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    let (session_id, project_id) = extract_session_notice_ids(raw)?;
    Some(RealtimeNotice::SessionDeleted {
        session_id,
        project_id,
    })
}

fn extract_bot_id(payload: &Value) -> Option<String> {
    extract_non_empty_str(payload, &["botId", "bot_id"])
        .or_else(|| {
            payload
                .get("bot")
                .and_then(|b| extract_non_empty_str(b, &["botId", "bot_id", "id"]))
        })
        .or_else(|| {
            payload
                .get("routine")
                .and_then(|r| extract_non_empty_str(r, &["botId", "bot_id"]))
        })
        .or_else(|| {
            payload
                .get("run")
                .and_then(|r| extract_non_empty_str(r, &["botId", "bot_id"]))
        })
}

fn classify_bot_envelope_notices(raw: &RawEventEnvelope) -> Vec<RealtimeNotice> {
    let ty = raw.event_type.as_str();
    let payload = &raw.payload;
    let bot_id = extract_bot_id(payload);
    let conversation_id = extract_non_empty_str(payload, &["conversationId", "conversation_id"]);
    let mut notices = Vec::new();

    match ty {
        "bots.estop.updated" | "bots.estop" => {
            let active = payload
                .get("active")
                .or_else(|| payload.get("estop"))
                .and_then(Value::as_bool);
            notices.push(RealtimeNotice::BotsEstopUpdated { active });
        }
        "bot.created" | "bot.updated" | "bot.deleted" => {
            notices.push(RealtimeNotice::BotsUpdated {
                bot_id,
                event_type: ty.to_string(),
            });
        }
        "bot.approval.created"
        | "bot.approval.approved"
        | "bot.approval.consumed"
        | "bot.approval.denied"
        | "bot_ticket.dispatched" => {
            notices.push(RealtimeNotice::BotApprovalsUpdated {
                bot_id,
                event_type: ty.to_string(),
            });
        }
        "bot.routine.created"
        | "bot.routine.updated"
        | "bot.routine.deleted"
        | "bot.run.created" => {
            let routine_id =
                extract_non_empty_str(payload, &["routineId", "routine_id"]).or_else(|| {
                    payload
                        .get("routine")
                        .and_then(|r| extract_non_empty_str(r, &["routineId", "id"]))
                });
            notices.push(RealtimeNotice::ScheduleUpdated {
                action: Some(ty.to_string()),
                bot_id: bot_id.clone(),
                routine_id,
            });
            if let Some(bid) = bot_id {
                notices.push(RealtimeNotice::BotChatUpdated {
                    bot_id: bid,
                    conversation_id,
                    event_type: ty.to_string(),
                    progress: None,
                });
            }
        }
        "bot.genui_block" => {
            let synthetic = serde_json::json!({
                "type": ty,
                "payload": payload,
            });
            if let Some(genui) = crate::genui::parse_bot_genui_ws_event(&synthetic) {
                notices.push(RealtimeNotice::BotGenUiBlock {
                    bot_id: genui.bot_id,
                    block_id: genui.block_id,
                });
            }
        }
        _ if ty.starts_with("bot.browser.") => {
            let synthetic = serde_json::json!({
                "type": ty,
                "payload": payload,
            });
            if let Some(notice) = parse_bot_browser_ws_event(&synthetic) {
                notices.push(notice);
            }
        }
        "bot.page_updated" => {
            if let (Some(bot_id), Some(page_id)) = (
                bot_id,
                extract_non_empty_str(payload, &["pageId", "page_id"]),
            ) {
                notices.push(RealtimeNotice::BotPageUpdated {
                    bot_id,
                    page_id,
                    revoked: matches!(
                        payload.get("action").and_then(Value::as_str),
                        Some("revoked" | "deleted")
                    ),
                });
            }
        }
        ty if ty.starts_with("bot.memory.") => {
            if let Some(bid) = bot_id {
                notices.push(RealtimeNotice::BotMemoryUpdated {
                    bot_id: bid,
                    event_type: ty.to_string(),
                });
            }
        }
        _ if ty.starts_with("bot.chat.")
            || ty.starts_with("bot.run.")
            || ty.starts_with("bot.page.")
            || ty.starts_with("bot.tool.")
            || ty.starts_with("bot.binding.")
            || ty.starts_with("bot.channel_binding.")
            || ty.starts_with("bot.capability.")
            || ty.starts_with("bot.watch.")
            || ty.starts_with("bot.skill.") =>
        {
            let synthetic = serde_json::json!({
                "type": ty,
                "payload": payload,
            });
            if let Some(stream) = parse_bot_chat_stream_ws_event(&synthetic) {
                notices.push(stream);
            } else if let Some(progress) = parse_bot_chat_progress_ws_event(&synthetic) {
                notices.push(progress);
            } else if let Some(bid) = bot_id {
                notices.push(RealtimeNotice::BotChatUpdated {
                    bot_id: bid,
                    conversation_id,
                    event_type: ty.to_string(),
                    progress: parse_bot_chat_progress(ty, payload),
                });
            }
        }
        _ => {}
    }

    notices
}

/// Maps a `/ws` `RawEventEnvelope` into discrete `RealtimeNotice` triggers for live UI synchronization.
pub fn classify_realtime_event_notices(raw: &RawEventEnvelope) -> Vec<RealtimeNotice> {
    if let Some(notice) = parse_qa_or_host_event(raw) {
        return vec![notice];
    }

    let payload = &raw.payload;
    match raw.event_type.as_str() {
        "agent.turn.progress" => parse_session_turn_progress(raw).into_iter().collect(),
        "agent.turn.failed" => parse_session_turn_failed(raw).into_iter().collect(),
        "provider.limit_reached" => ProviderLimitReachedNotice::deserialize(payload)
            .ok()
            .filter(|notice| {
                !notice.session_id.trim().is_empty() && !notice.provider.trim().is_empty()
            })
            .map(RealtimeNotice::ProviderLimitReached)
            .into_iter()
            .collect(),
        "personal_assist.style_changed" => vec![RealtimeNotice::PersonalStyleChanged],
        "personal_assist.access_revoked" => vec![RealtimeNotice::PersonalAccessRevoked],
        "personal_assist.capability_changed" => vec![RealtimeNotice::PersonalCapabilityChanged],
        "providers.updated" => vec![RealtimeNotice::ProvidersUpdated {
            provider: extract_non_empty_str(payload, &["provider", "providerId"]),
            reason: extract_non_empty_str(payload, &["reason"]),
        }],
        "schedule.updated" => vec![RealtimeNotice::ScheduleUpdated {
            action: extract_non_empty_str(payload, &["action"]),
            bot_id: extract_bot_id(payload),
            routine_id: extract_non_empty_str(payload, &["routineId", "routine_id"]),
        }],
        "af.compositions.updated" => vec![RealtimeNotice::AfCompositionsUpdated {
            project_id: extract_non_empty_str(payload, &["projectId", "project_id"]),
            composition_id: extract_non_empty_str(payload, &["compositionId", "id"]),
            action: extract_non_empty_str(payload, &["action"]),
        }],
        "session.archived" => extract_archived_session_notice(raw).into_iter().collect(),
        "session.deleted" => extract_deleted_session_notice(raw).into_iter().collect(),
        "session.updated" if is_archived_session_payload(payload) => {
            extract_archived_session_notice(raw).into_iter().collect()
        }
        "session.updated" | "session.unarchived" => {
            let session_id = payload
                .get("session")
                .and_then(|s| extract_non_empty_str(s, &["id", "sessionId", "session_id"]))
                .or_else(|| extract_non_empty_str(payload, &["sessionId", "session_id", "id"]))
                .or_else(|| {
                    raw.session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            session_id
                .map(|session_id| RealtimeNotice::SessionUpdated { session_id })
                .into_iter()
                .collect()
        }
        "session.flow.updated" => {
            let session_id =
                extract_non_empty_str(payload, &["sessionId", "session_id"]).or_else(|| {
                    raw.session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            session_id
                .map(|session_id| RealtimeNotice::SessionFlowUpdated { session_id })
                .into_iter()
                .collect()
        }
        "artifact.created" => {
            let session_id = payload
                .get("artifact")
                .and_then(|a| extract_non_empty_str(a, &["sessionId", "session_id"]))
                .or_else(|| extract_non_empty_str(payload, &["sessionId", "session_id"]))
                .or_else(|| {
                    raw.session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            vec![RealtimeNotice::SessionArtifactCreated { session_id }]
        }
        ty @ ("session.tool_approval.requested" | "session.tool_approval.resolved") => {
            let session_id =
                extract_non_empty_str(payload, &["sessionId", "session_id"]).or_else(|| {
                    raw.session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            session_id
                .map(|session_id| RealtimeNotice::SessionToolApprovalUpdated {
                    session_id,
                    approval_id: extract_non_empty_str(payload, &["approvalId", "approval_id"]),
                    event_type: ty.to_string(),
                    security_warning: extract_non_empty_str(
                        payload,
                        &["securityWarning", "security_warning"],
                    )
                    .or_else(|| {
                        payload.get("approval").and_then(|a| {
                            extract_non_empty_str(a, &["securityWarning", "security_warning"])
                        })
                    }),
                })
                .into_iter()
                .collect()
        }
        "session.secret_request.updated" => extract_non_empty_str(payload, &["sessionId"])
            .or_else(|| {
                raw.session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .map(|session_id| RealtimeNotice::SessionSecretRequestUpdated {
                session_id,
                request_id: extract_non_empty_str(payload, &["requestId"]),
                status: serde_json::from_value(payload["status"].clone())
                    .unwrap_or(crate::secret_requests::SecretRequestStatus::Unknown),
            })
            .into_iter()
            .collect(),
        ty @ ("session.queue.added"
        | "session.queue.updated"
        | "session.queue.sent_now"
        | "session.queue.deleted"
        | "message.queued"
        | "message.dequeued"
        | "message.edited") => {
            let session_id =
                extract_non_empty_str(payload, &["sessionId", "session_id"]).or_else(|| {
                    raw.session_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            session_id
                .map(|session_id| RealtimeNotice::SessionQueueUpdated {
                    session_id,
                    message_id: extract_non_empty_str(payload, &["messageId", "message_id"]),
                    event_type: ty.to_string(),
                    reason: extract_non_empty_str(payload, &["reason"]),
                })
                .into_iter()
                .collect()
        }
        "project.removed" | "project.archived" | "project.deleted" => {
            let project_id = extract_non_empty_str(payload, &["projectId", "id"]).or_else(|| {
                payload
                    .get("project")
                    .and_then(|p| extract_non_empty_str(p, &["id"]))
            });
            project_id
                .map(|pid| RealtimeNotice::ProjectRemoved { project_id: pid })
                .into_iter()
                .collect()
        }
        ty if ty.starts_with("automation.") => {
            let automation_id =
                extract_non_empty_str(payload, &["automationId", "automation_id", "id"]).or_else(
                    || {
                        payload
                            .get("automation")
                            .and_then(|a| extract_non_empty_str(a, &["id"]))
                    },
                );
            vec![RealtimeNotice::AutomationsUpdated {
                automation_id,
                event_type: ty.to_string(),
            }]
        }
        "workflow.trial.updated" => {
            serde_json::from_value::<crate::workflows::WorkflowTrialUpdatedPayload>(payload.clone())
                .ok()
                .filter(|p| !p.bot_id.trim().is_empty() && !p.trial_id.trim().is_empty())
                .map(RealtimeNotice::WorkflowTrialUpdated)
                .into_iter()
                .collect()
        }
        ty if ty.starts_with("workflow.") => vec![RealtimeNotice::WorkflowUpdated {
            bot_id: extract_bot_id(payload),
            workflow_id: extract_non_empty_str(payload, &["workflowId", "workflow_id"]),
            run_id: extract_non_empty_str(payload, &["runId", "run_id", "workflowRunId"]),
            event_type: ty.to_string(),
        }],
        ty if ty.starts_with("connector.") => {
            let connector_id =
                extract_non_empty_str(payload, &["connectorId", "connector_id", "id"]).or_else(
                    || {
                        payload
                            .get("connector")
                            .and_then(|c| extract_non_empty_str(c, &["id"]))
                    },
                );
            vec![RealtimeNotice::ConnectorsUpdated {
                connector_id,
                event_type: ty.to_string(),
            }]
        }
        ty if ty.starts_with("room.") => parse_room_event(ty, payload).into_iter().collect(),
        _ => classify_bot_envelope_notices(raw),
    }
}

fn parse_room_ws_event(event: &Value) -> Option<RealtimeNotice> {
    let event_type = event
        .get("type")
        .or_else(|| event.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("room."))?;
    let payload = event.get("payload").unwrap_or(event);
    parse_room_event(event_type, payload)
}

fn parse_room_event(event_type: &str, payload: &Value) -> Option<RealtimeNotice> {
    match event_type {
        "room.progress" => serde_json::from_value::<RoomProgressEvent>(payload.clone())
            .ok()
            .filter(|ev| !ev.room_id.trim().is_empty() && !ev.bot_id.trim().is_empty())
            .map(RealtimeNotice::RoomProgress),
        "room.message" => {
            let parsed_message = payload
                .get("message")
                .and_then(|m| serde_json::from_value::<RoomMessage>(m.clone()).ok())
                .or_else(|| {
                    (payload.get("messageId").is_some() || payload.get("msgId").is_some())
                        .then(|| serde_json::from_value::<RoomMessage>(payload.clone()).ok())
                        .flatten()
                });
            let room_id = extract_non_empty_str(payload, &["roomId", "room_id"]).or_else(|| {
                parsed_message
                    .as_ref()
                    .map(|m| m.room_id.trim().to_string())
                    .filter(|s| !s.is_empty())
            })?;
            Some(RealtimeNotice::RoomMessage {
                room_id,
                chain_id: extract_non_empty_str(payload, &["chainId", "chain_id"]),
                state: extract_non_empty_str(payload, &["state"]),
                turn_seq: payload
                    .get("turnSeq")
                    .or_else(|| payload.get("turn_seq"))
                    .and_then(Value::as_i64),
                message: parsed_message.map(Box::new),
            })
        }
        "room.updated"
        | "room.completed"
        | "room.chain_completed"
        | "room.halted"
        | "room.halted_loop"
        | "room.halted_budget"
        | "room.created"
        | "room.archived"
        | "room.card_created"
        | "room.card_updated"
        | "room.card_settled" => {
            let room_id = extract_non_empty_str(payload, &["roomId", "room_id"])?;
            let state = extract_non_empty_str(payload, &["state"]).or_else(|| match event_type {
                "room.completed" => Some("COMPLETED".to_string()),
                "room.halted_loop" => Some("HALTED_LOOP".to_string()),
                "room.halted" | "room.halted_budget" => Some("HALTED".to_string()),
                "room.archived" => Some("ARCHIVED".to_string()),
                _ => None,
            });
            let hop_count = payload
                .get("hopCount")
                .or_else(|| payload.get("hops"))
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let max_hops = payload
                .get("maxHops")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let turn_seq = payload
                .get("turnSeq")
                .or_else(|| payload.get("turn_seq"))
                .and_then(Value::as_i64);
            let members = payload
                .get("members")
                .and_then(|v| serde_json::from_value::<Vec<RoomMemberRef>>(v.clone()).ok());
            Some(RealtimeNotice::RoomUpdated {
                room_id,
                event_type: event_type.to_string(),
                name: extract_non_empty_str(payload, &["name", "title"]),
                mode: extract_non_empty_str(payload, &["mode"]),
                state,
                turn_owner: extract_non_empty_str(payload, &["turnOwner", "turn_owner"]),
                turn_seq,
                hop_count,
                max_hops,
                active_chain_id: extract_non_empty_str(
                    payload,
                    &["activeChainId", "active_chain_id", "chainId"],
                ),
                halt_reason: extract_non_empty_str(
                    payload,
                    &["haltReason", "haltedReason", "reason"],
                ),
                members,
            })
        }
        _ => None,
    }
}

fn parse_session_turn_progress(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    let payload = &raw.payload;
    let session_id =
        extract_non_empty_str(payload, &["sessionId", "session_id"]).or_else(|| {
            raw.session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })?;
    let turn_id = extract_non_empty_str(payload, &["turnId", "turn_id"])?;
    let label = extract_non_empty_str(payload, &["label"])?;
    let phase = extract_non_empty_str(payload, &["phase"]);
    let heartbeat = payload
        .get("heartbeat")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(RealtimeNotice::SessionTurnProgress {
        session_id,
        turn_id,
        label,
        phase,
        heartbeat,
    })
}

fn parse_session_turn_failed(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    let payload = &raw.payload;
    let session_id =
        extract_non_empty_str(payload, &["sessionId", "session_id"]).or_else(|| {
            raw.session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })?;
    let turn_id = extract_non_empty_str(payload, &["turnId", "turn_id"]);
    let err_obj = payload.get("error");
    let error_code = err_obj
        .and_then(|e| extract_non_empty_str(e, &["code"]))
        .or_else(|| extract_non_empty_str(payload, &["code", "errorCode", "error_code"]));
    let error_message = err_obj
        .and_then(|e| extract_non_empty_str(e, &["message"]))
        .or_else(|| extract_non_empty_str(payload, &["message", "errorMessage", "error_message"]));
    Some(RealtimeNotice::SessionTurnFailed {
        session_id,
        turn_id,
        error_code,
        error_message,
    })
}

fn parse_qa_or_host_event(raw: &RawEventEnvelope) -> Option<RealtimeNotice> {
    match raw.event_type.as_str() {
        "qa.result" => {
            let p = &raw.payload;
            let request_id = p.get("requestId").and_then(Value::as_str)?.to_string();
            let af_run = p.get("afRun").and_then(Value::as_str)?.to_string();
            let platform: QaPlatform = serde_json::from_value(p.get("platform")?.clone()).ok()?;
            let attempt = p.get("attempt").and_then(Value::as_u64)? as u32;
            let status: QaVerdict = serde_json::from_value(p.get("status")?.clone()).ok()?;
            Some(RealtimeNotice::QaResult {
                request_id,
                project_id: p
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                af_run,
                card_key: p.get("cardKey").and_then(Value::as_str).map(str::to_string),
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
        "qa.mobile.activity" => {
            let p = &raw.payload;
            Some(RealtimeNotice::QaMobileActivity {
                platform: p
                    .get("platform")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                device_id: p
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                action: p.get("action").and_then(Value::as_str).map(str::to_string),
            })
        }
        "host.mode_changed" => {
            let mode: HostMode = serde_json::from_value(raw.payload.get("mode")?.clone()).ok()?;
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
    fn only_factory_events_with_a_project_name_the_project_to_read_again() {
        let raw = |event_type: &str, payload: serde_json::Value| RawEventEnvelope {
            seq: 1,
            session_id: None,
            event_type: event_type.into(),
            payload,
            ts: String::new(),
        };
        for event_type in [
            "factory.item.updated",
            "factory.loop.updated",
            "factory.lesson.updated",
            "factory.digest.created",
        ] {
            let event = raw(event_type, serde_json::json!({"projectId": "p1"}));
            assert_eq!(factory_project_id(&event), Some("p1"), "{event_type}");
        }
        let other = raw("session.updated", serde_json::json!({"projectId": "p1"}));
        assert_eq!(factory_project_id(&other), None);
        let nameless = raw("factory.item.updated", serde_json::json!({}));
        assert_eq!(factory_project_id(&nameless), None);
        let blank = raw(
            "factory.item.updated",
            serde_json::json!({"projectId": "  "}),
        );
        assert_eq!(factory_project_id(&blank), None);
    }

    #[test]
    fn factory_stop_marker_tracks_kill_switch_and_revision() {
        let off = serde_json::json!({"factory": {"killSwitch": false, "killSwitchRevision": 0}});
        let on = serde_json::json!({"factory": {"killSwitch": true, "killSwitchRevision": 1}});
        let unrelated = serde_json::json!({
            "factory": {"killSwitch": false, "killSwitchRevision": 0},
            "automations": {"enabled": true}
        });
        assert_eq!(factory_stop_marker(&off), (Some(false), Some(0)));
        assert_eq!(factory_stop_marker(&unrelated), factory_stop_marker(&off));
        assert_ne!(factory_stop_marker(&on), factory_stop_marker(&off));
        assert_eq!(factory_stop_marker(&serde_json::json!({})), (None, None));
    }

    #[test]
    fn classifies_private_personal_assist_notices() {
        for (kind, seq, expected) in [
            (
                "personal_assist.style_changed",
                1,
                RealtimeNotice::PersonalStyleChanged,
            ),
            (
                "personal_assist.access_revoked",
                1,
                RealtimeNotice::PersonalAccessRevoked,
            ),
            (
                "personal_assist.capability_changed",
                0,
                RealtimeNotice::PersonalCapabilityChanged,
            ),
        ] {
            let frame = serde_json::json!({
                "type": "events",
                "events": [{
                    "seq": seq,
                    "type": kind,
                    "payload": {},
                    "sessionId": null,
                    "ts": 1_766_000_000_000_i64
                }]
            });
            let WsServerMessage::Events { events } = serde_json::from_value(frame).unwrap() else {
                panic!("expected an events frame");
            };
            let notices = classify_realtime_event_notices(&events[0]);
            assert_eq!(notices, vec![expected]);
        }
    }

    #[test]
    fn a_bot_page_event_names_the_page_and_whether_it_was_revoked() {
        for (action, revoked) in [
            ("revoked", true),
            ("deleted", true),
            ("updated", false),
            ("created", false),
        ] {
            let raw = RawEventEnvelope {
                seq: 7,
                session_id: None,
                event_type: "bot.page_updated".into(),
                payload: serde_json::json!({"botId": "bot-1", "pageId": "page-1", "action": action}),
                ts: String::new(),
            };
            assert_eq!(
                classify_realtime_event_notices(&raw),
                vec![RealtimeNotice::BotPageUpdated {
                    bot_id: "bot-1".into(),
                    page_id: "page-1".into(),
                    revoked,
                }]
            );
        }
    }

    #[test]
    fn classifies_provider_limit_with_exact_retry_text_and_optional_metadata() {
        let mut raw = RawEventEnvelope {
            seq: 42,
            session_id: Some("session-1".into()),
            event_type: "provider.limit_reached".into(),
            payload: serde_json::json!({
                "sessionId": "session-1",
                "projectId": null,
                "provider": "provider-a",
                "model": "large",
                "role": "orchestrator",
                "message": "사용 한도에 도달했습니다.",
                "resetsAt": "2026-11-30T00:00:00Z",
                "lastPrompt": "이어 주세요.\n두 번째 줄"
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&raw),
            vec![RealtimeNotice::ProviderLimitReached(
                ProviderLimitReachedNotice {
                    session_id: "session-1".into(),
                    project_id: None,
                    provider: "provider-a".into(),
                    model: Some("large".into()),
                    role: "orchestrator".into(),
                    message: "사용 한도에 도달했습니다.".into(),
                    resets_at: Some("2026-11-30T00:00:00Z".into()),
                    last_prompt: "이어 주세요.\n두 번째 줄".into(),
                }
            )]
        );
        raw.payload["lastPrompt"] = Value::Null;
        assert!(classify_realtime_event_notices(&raw).is_empty());
    }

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

    #[test]
    fn classifies_agent_turn_progress_and_skips_transcript_reload() {
        let raw = RawEventEnvelope {
            seq: 88,
            session_id: Some("sess-1".into()),
            event_type: "agent.turn.progress".into(),
            payload: serde_json::json!({
                "sessionId": "sess-1",
                "turnId": "turn-42",
                "label": "도구 결과 정리 중…",
                "phase": "thinking",
                "heartbeat": true
            }),
            ts: String::new(),
        };
        assert_eq!(transcript_session_id(&raw), None);
        assert_eq!(
            classify_realtime_event_notices(&raw),
            vec![RealtimeNotice::SessionTurnProgress {
                session_id: "sess-1".into(),
                turn_id: "turn-42".into(),
                label: "도구 결과 정리 중…".into(),
                phase: Some("thinking".into()),
                heartbeat: true,
            }]
        );

        let minimal = RawEventEnvelope {
            seq: 89,
            session_id: Some("sess-2".into()),
            event_type: "agent.turn.progress".into(),
            payload: serde_json::json!({
                "sessionId": "sess-2",
                "turnId": "turn-99",
                "label": "응답 준비 중…"
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&minimal),
            vec![RealtimeNotice::SessionTurnProgress {
                session_id: "sess-2".into(),
                turn_id: "turn-99".into(),
                label: "응답 준비 중…".into(),
                phase: None,
                heartbeat: false,
            }]
        );
    }

    #[test]
    fn parses_bot_chat_progress_and_preserves_legacy_bot_chat_message() {
        for (raw_phase, expected_phase) in [
            ("pass1", BotChatPhase::Pass1),
            ("waiting_workspace", BotChatPhase::WaitingWorkspace),
            ("pass2", BotChatPhase::Pass2),
            ("single", BotChatPhase::Single),
        ] {
            let envelope = RawEventEnvelope {
                seq: 101,
                session_id: None,
                event_type: "bot.chat.progress".into(),
                payload: serde_json::json!({
                    "botId": "bot-dd",
                    "conversationId": "conv-1",
                    "messageId": "msg-7",
                    "phase": raw_phase,
                    "label": "2단계 심화 실행 중…",
                    "heartbeat": true
                }),
                ts: String::new(),
            };
            assert_eq!(
                classify_realtime_event_notices(&envelope),
                vec![RealtimeNotice::BotChatProgress {
                    bot_id: "bot-dd".into(),
                    conversation_id: Some("conv-1".into()),
                    message_id: "msg-7".into(),
                    phase: expected_phase,
                    label: "2단계 심화 실행 중…".into(),
                    heartbeat: true,
                }]
            );

            let ws_event = serde_json::json!({
                "type": "bot.chat.progress",
                "payload": {
                    "botId": "bot-dd",
                    "conversationId": "conv-1",
                    "messageId": "msg-7",
                    "phase": raw_phase,
                    "label": "1단계 심화 프롬프트 재작성 중…"
                }
            });
            assert_eq!(
                parse_bot_chat_progress_ws_event(&ws_event),
                Some(RealtimeNotice::BotChatProgress {
                    bot_id: "bot-dd".into(),
                    conversation_id: Some("conv-1".into()),
                    message_id: "msg-7".into(),
                    phase: expected_phase,
                    label: "1단계 심화 프롬프트 재작성 중…".into(),
                    heartbeat: false,
                })
            );
        }

        let legacy = RawEventEnvelope {
            seq: 102,
            session_id: None,
            event_type: "bot.chat.message".into(),
            payload: serde_json::json!({
                "botId": "bot-dd",
                "conversationId": "conv-1",
                "messageId": "msg-7",
                "phase": "pass2"
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&legacy),
            vec![RealtimeNotice::BotChatUpdated {
                bot_id: "bot-dd".into(),
                conversation_id: Some("conv-1".into()),
                event_type: "bot.chat.message".into(),
                progress: Some(BotChatProgress {
                    message_id: "msg-7".into(),
                    phase: BotChatPhase::Pass2,
                    is_final: None,
                    label: None,
                    heartbeat: false,
                }),
            }]
        );

        let with_unknown_and_final = RawEventEnvelope {
            seq: 103,
            session_id: None,
            event_type: "bot.chat.message".into(),
            payload: serde_json::json!({
                "botId": "bot-dd",
                "conversationId": "conv-1",
                "messageId": "msg-8",
                "phase": "future_phase",
                "isFinal": true
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&with_unknown_and_final),
            vec![RealtimeNotice::BotChatUpdated {
                bot_id: "bot-dd".into(),
                conversation_id: Some("conv-1".into()),
                event_type: "bot.chat.message".into(),
                progress: Some(BotChatProgress {
                    message_id: "msg-8".into(),
                    phase: BotChatPhase::Unknown,
                    is_final: Some(true),
                    label: None,
                    heartbeat: false,
                }),
            }]
        );
        assert!(!BotChatPhase::Unknown.is_final());
        assert!(!BotChatPhase::Pending.is_final());
        assert!(!BotChatPhase::WaitingWorkspace.is_final());
        assert!(BotChatPhase::Done.is_final());
        assert!(BotChatPhase::Failed.is_final());

        let pending_env = RawEventEnvelope {
            seq: 104,
            session_id: None,
            event_type: "bot.chat.message".into(),
            payload: serde_json::json!({
                "botId": "bot-dd",
                "conversationId": "conv-1",
                "messageId": "msg-9",
                "phase": "pending",
                "isFinal": false
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&pending_env),
            vec![RealtimeNotice::BotChatUpdated {
                bot_id: "bot-dd".into(),
                conversation_id: Some("conv-1".into()),
                event_type: "bot.chat.message".into(),
                progress: Some(BotChatProgress {
                    message_id: "msg-9".into(),
                    phase: BotChatPhase::Pending,
                    is_final: Some(false),
                    label: None,
                    heartbeat: false,
                }),
            }]
        );
    }

    #[test]
    fn classifies_room_message_updated_and_progress_events() {
        let msg_env = RawEventEnvelope {
            seq: 201,
            session_id: None,
            event_type: "room.message".into(),
            payload: serde_json::json!({
                "roomId": "room-1",
                "chainId": "chain-1",
                "state": "TURN_ACTIVE",
                "turnSeq": 3,
                "message": {
                    "messageId": "rm-1",
                    "roomId": "room-1",
                    "senderRole": "assistant",
                    "senderBotId": "bot-claude",
                    "content": "리뷰 완료",
                    "provider": "claude",
                    "model": "claude-opus-4-6",
                    "hop": 2,
                    "status": "done"
                }
            }),
            ts: String::new(),
        };
        let notices = classify_realtime_event_notices(&msg_env);
        assert_eq!(notices.len(), 1);
        assert!(matches!(
            &notices[0],
            RealtimeNotice::RoomMessage {
                room_id,
                turn_seq: Some(3),
                message: Some(m),
                ..
            } if room_id == "room-1"
                && m.message_id == "rm-1"
                && m.provider.as_deref() == Some("claude")
                && m.model.as_deref() == Some("claude-opus-4-6")
        ));

        let upd_env = RawEventEnvelope {
            seq: 202,
            session_id: None,
            event_type: "room.completed".into(),
            payload: serde_json::json!({
                "roomId": "room-1",
                "chainId": "chain-1",
                "turnSeq": 4,
                "hopCount": 2,
                "members": ["bot-codex", "bot-claude"]
            }),
            ts: String::new(),
        };
        let upd_notices = classify_realtime_event_notices(&upd_env);
        assert!(matches!(
            upd_notices.as_slice(),
            [RealtimeNotice::RoomUpdated {
                room_id,
                state: Some(st),
                hop_count: Some(2),
                members: Some(mems),
                ..
            }] if room_id == "room-1" && st == "COMPLETED" && mems.len() == 2
        ));

        let prog_env = RawEventEnvelope {
            seq: 203,
            session_id: None,
            event_type: "room.progress".into(),
            payload: serde_json::json!({
                "roomId": "room-1",
                "chainId": "chain-1",
                "botId": "bot-codex",
                "displayName": "구현봇",
                "provider": "codex",
                "model": "gpt-5.4",
                "hop": 1,
                "maxHops": 6,
                "phase": "running",
                "label": "구현봇 · 응답 생성 중…",
                "heartbeat": true,
                "hasOutput": false
            }),
            ts: String::new(),
        };
        let prog_notices = classify_realtime_event_notices(&prog_env);
        assert!(matches!(
            prog_notices.as_slice(),
            [RealtimeNotice::RoomProgress(ev)]
                if ev.room_id == "room-1"
                    && ev.bot_id == "bot-codex"
                    && ev.provider.as_deref() == Some("codex")
                    && ev.heartbeat
        ));
    }

    #[test]
    fn dispatched_ticket_refreshes_approvals_without_a_bot_id() {
        let mut event = RawEventEnvelope {
            seq: 1,
            session_id: None,
            event_type: "bot_ticket.issued".into(),
            payload: serde_json::json!({"approvalId":"X","action":"deny","status":"denied"}),
            ts: String::new(),
        };
        assert!(classify_realtime_event_notices(&event).is_empty());
        event.event_type = "bot_ticket.dispatched".into();
        assert!(matches!(classify_realtime_event_notices(&event).as_slice(),
            [RealtimeNotice::BotApprovalsUpdated{bot_id:None,event_type}] if event_type=="bot_ticket.dispatched"));
    }

    #[test]
    fn classifies_bot_approval_approved_room_cards_and_automation_workflow_connector_events() {
        let approval_env = RawEventEnvelope {
            seq: 301,
            session_id: None,
            event_type: "bot.approval.approved".into(),
            payload: serde_json::json!({ "botId": "bot-1", "approvalId": "ap-1" }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&approval_env).as_slice(),
            [RealtimeNotice::BotApprovalsUpdated { bot_id: Some(b), event_type }]
                if b == "bot-1" && event_type == "bot.approval.approved"
        ));

        for ev_type in [
            "room.card_created",
            "room.card_updated",
            "room.card_settled",
            "room.halted_budget",
        ] {
            let room_env = RawEventEnvelope {
                seq: 302,
                session_id: None,
                event_type: ev_type.into(),
                payload: serde_json::json!({ "roomId": "room-9" }),
                ts: String::new(),
            };
            assert!(matches!(
                classify_realtime_event_notices(&room_env).as_slice(),
                [RealtimeNotice::RoomUpdated { room_id, event_type, .. }]
                    if room_id == "room-9" && event_type == ev_type
            ));
        }

        for ev_type in [
            "automation.created",
            "automation.updated",
            "automation.run.started",
            "automation.run.cancelled",
        ] {
            let auto_env = RawEventEnvelope {
                seq: 303,
                session_id: None,
                event_type: ev_type.into(),
                payload: serde_json::json!({ "automationId": "auto-1" }),
                ts: String::new(),
            };
            assert!(matches!(
                classify_realtime_event_notices(&auto_env).as_slice(),
                [RealtimeNotice::AutomationsUpdated { automation_id: Some(id), event_type }]
                    if id == "auto-1" && event_type == ev_type
            ));
        }

        let wf_env = RawEventEnvelope {
            seq: 304,
            session_id: None,
            event_type: "workflow.handoff.completed".into(),
            payload: serde_json::json!({ "botId": "bot-2", "workflowId": "wf-1", "runId": "run-7" }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&wf_env).as_slice(),
            [RealtimeNotice::WorkflowUpdated { bot_id: Some(b), workflow_id: Some(w), run_id: Some(r), event_type }]
                if b == "bot-2" && w == "wf-1" && r == "run-7" && event_type == "workflow.handoff.completed"
        ));

        let conn_env = RawEventEnvelope {
            seq: 305,
            session_id: None,
            event_type: "connector.upserted".into(),
            payload: serde_json::json!({ "connectorId": "conn-1" }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&conn_env).as_slice(),
            [RealtimeNotice::ConnectorsUpdated { connector_id: Some(id), event_type }]
                if id == "conn-1" && event_type == "connector.upserted"
        ));

        let bind_env = RawEventEnvelope {
            seq: 306,
            session_id: None,
            event_type: "bot.channel_binding.deleted".into(),
            payload: serde_json::json!({ "botId": "bot-3" }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&bind_env).as_slice(),
            [RealtimeNotice::BotChatUpdated { bot_id, event_type, .. }]
                if bot_id == "bot-3" && event_type == "bot.channel_binding.deleted"
        ));

        let del_conv_env = RawEventEnvelope {
            seq: 307,
            session_id: None,
            event_type: "bot.chat.conversation_deleted".into(),
            payload: serde_json::json!({ "botId": "bot-3", "conversationId": "conv-old" }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&del_conv_env).as_slice(),
            [RealtimeNotice::BotChatUpdated { bot_id, conversation_id: Some(cid), event_type, .. }]
                if bot_id == "bot-3" && cid == "conv-old" && event_type == "bot.chat.conversation_deleted"
        ));
    }

    #[test]
    fn agent_turn_failed_emits_session_turn_failed_with_error_code() {
        let env = RawEventEnvelope {
            seq: 401,
            session_id: Some("sess-auth-1".into()),
            event_type: "agent.turn.failed".into(),
            payload: serde_json::json!({
                "type": "turn.failed",
                "sessionId": "sess-auth-1",
                "threadId": "th-1",
                "turnId": "turn-1",
                "error": {
                    "code": "auth_required",
                    "message": "unauthorized",
                    "retryable": false
                }
            }),
            ts: String::new(),
        };
        assert_eq!(
            classify_realtime_event_notices(&env),
            vec![RealtimeNotice::SessionTurnFailed {
                session_id: "sess-auth-1".into(),
                turn_id: Some("turn-1".into()),
                error_code: Some("auth_required".into()),
                error_message: Some("unauthorized".into()),
            }]
        );
    }

    #[test]
    fn classifies_bot_memory_notices() {
        for ev_type in [
            "bot.memory.changed",
            "bot.memory.forgotten",
            "bot.memory.expired",
        ] {
            let env = RawEventEnvelope {
                seq: 503,
                session_id: None,
                event_type: ev_type.into(),
                payload: serde_json::json!({ "botId": "bot-9" }),
                ts: String::new(),
            };
            assert_eq!(
                classify_realtime_event_notices(&env),
                vec![RealtimeNotice::BotMemoryUpdated {
                    bot_id: "bot-9".into(),
                    event_type: ev_type.into(),
                }]
            );
        }

        let memory_missing_bot = RawEventEnvelope {
            seq: 504,
            session_id: None,
            event_type: "bot.memory.changed".into(),
            payload: serde_json::json!({ "botId": "   " }),
            ts: String::new(),
        };
        assert!(classify_realtime_event_notices(&memory_missing_bot).is_empty());
    }

    #[tokio::test]
    async fn ws_ping_deadline_resets_on_incoming_frames_and_fires_when_idle() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::accept_async;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let active_pings = Arc::new(AtomicUsize::new(0));
        let idle_pings = Arc::new(AtomicUsize::new(0));
        let active_pings_srv = Arc::clone(&active_pings);
        let idle_pings_srv = Arc::clone(&idle_pings);
        let go_idle = Arc::new(tokio::sync::Notify::new());
        let go_idle_srv = Arc::clone(&go_idle);

        let server = tokio::spawn(async move {
            let (mut http_stream, _) = listener.accept().await.expect("accept http");
            let mut buf = [0u8; 2048];
            let _ = http_stream.read(&mut buf).await.expect("read http");
            let snap_body = serde_json::json!({
                "seq": 1,
                "runner": { "state": "connected" },
                "projects": [],
                "sessions": [],
                "inbox": []
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{snap_body}",
                snap_body.len()
            );
            http_stream
                .write_all(resp.as_bytes())
                .await
                .expect("write snap");
            drop(http_stream);

            let (ws_tcp, _) = listener.accept().await.expect("accept ws");
            let mut ws = accept_async(ws_tcp).await.expect("ws handshake");
            let hello = serde_json::json!({
                "type": "hello",
                "protocolVersion": 1,
                "serverVersion": "0.1.0",
                "seq": 1,
                "connectionId": "wsc_ping_reset_test"
            })
            .to_string();
            ws.send(Message::Text(hello.into())).await.expect("hello");

            let _ = ws.next().await;

            let deadline = tokio::time::Instant::now() + Duration::from_millis(480);
            let mut tick = tokio::time::interval(Duration::from_millis(40));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            while tokio::time::Instant::now() < deadline {
                tokio::select! {
                    _ = tick.tick() => {
                        let ev = serde_json::json!({
                            "type": "events",
                            "events": []
                        }).to_string();
                        if ws.send(Message::Text(ev.into())).await.is_err() {
                            return;
                        }
                    }
                    msg = ws.next() => {
                        if let Some(Ok(Message::Text(text))) = msg
                            && text.contains("\"type\":\"ping\"")
                        {
                            active_pings_srv.fetch_add(1, Ordering::AcqRel);
                        }
                    }
                }
            }

            go_idle_srv.notify_one();
            let idle_deadline = tokio::time::Instant::now() + Duration::from_millis(450);
            while tokio::time::Instant::now() < idle_deadline {
                match tokio::time::timeout(Duration::from_millis(80), ws.next()).await {
                    Ok(Some(Ok(Message::Text(text)))) => {
                        if text.contains("\"type\":\"ping\"") {
                            idle_pings_srv.fetch_add(1, Ordering::AcqRel);
                            let ev = serde_json::json!({
                                "type": "events",
                                "events": []
                            })
                            .to_string();
                            let _ = ws.send(Message::Text(ev.into())).await;
                            break;
                        }
                    }
                    Ok(None) | Ok(Some(Err(_))) => break,
                    _ => {}
                }
            }
        });

        let token = "t".repeat(32);
        let cfg = crate::config::DeskConfig::new(format!("http://{addr}"), token).expect("cfg");
        let client = DeskClient::new(cfg).expect("client");
        let opts = RealtimeOptions {
            initial_backoff: Duration::from_millis(50),
            max_backoff: Duration::from_millis(100),
            agent_events: None,
            heartbeat_interval: Duration::from_millis(150),
        };
        let handle = RealtimeClient::with_options(client, opts)
            .start()
            .await
            .expect("start");
        let mut notices = handle.subscribe_notices();
        go_idle.notified().await;
        let saw_ack = tokio::time::timeout(Duration::from_millis(500), async {
            loop {
                if matches!(notices.recv().await, Ok(RealtimeNotice::HeartbeatAck)) {
                    return true;
                }
            }
        })
        .await
        .unwrap_or(false);
        handle.shutdown().await;
        let _ = server.await;

        assert_eq!(active_pings.load(Ordering::Acquire), 0);
        assert!(idle_pings.load(Ordering::Acquire) >= 1);
        assert!(saw_ack);
    }

    #[test]
    fn session_flow_and_session_artifact_events_classify_with_session_id() {
        let flow_env = RawEventEnvelope {
            seq: 401,
            session_id: None,
            event_type: "session.flow.updated".into(),
            payload: serde_json::json!({ "sessionId": "sess-flow-1", "stepCount": 3 }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&flow_env).as_slice(),
            [RealtimeNotice::SessionFlowUpdated { session_id }] if session_id == "sess-flow-1"
        ));

        let flow_fallback = RawEventEnvelope {
            seq: 402,
            session_id: Some("sess-flow-2".into()),
            event_type: "session.flow.updated".into(),
            payload: serde_json::json!({}),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&flow_fallback).as_slice(),
            [RealtimeNotice::SessionFlowUpdated { session_id }] if session_id == "sess-flow-2"
        ));

        let artifact_env = RawEventEnvelope {
            seq: 403,
            session_id: None,
            event_type: "artifact.created".into(),
            payload: serde_json::json!({ "artifact": { "id": "art-1", "sessionId": "sess-art-1" } }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&artifact_env).as_slice(),
            [RealtimeNotice::SessionArtifactCreated { session_id: Some(session_id) }]
                if session_id == "sess-art-1"
        ));

        let artifact_unscoped = RawEventEnvelope {
            seq: 404,
            session_id: None,
            event_type: "artifact.created".into(),
            payload: serde_json::json!({ "artifact": { "id": "art-2" } }),
            ts: String::new(),
        };
        assert!(matches!(
            classify_realtime_event_notices(&artifact_unscoped).as_slice(),
            [RealtimeNotice::SessionArtifactCreated { session_id: None }]
        ));
    }
}
