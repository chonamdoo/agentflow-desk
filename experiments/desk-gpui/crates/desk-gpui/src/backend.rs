use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use desk_protocol::{
    ApprovalDecider, ApprovalDecision, DeskClient, DeskConfig, DeskState, DiffResult, DiffScope,
    DiscoveredDesk, Item, PtyBinding, PtyBindingStore, PtyClient, PtyEvent, RealtimeClient,
    RealtimeHandle, RealtimeNotice, RuntimeResponse, SessionSnapshot, StartSessionOutcome,
    StartSessionRequest, WhenBusy, discover_local_desk,
};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::cli::Args;
use crate::inbox_pane::InboxItemView;
use crate::new_session_modal::NewSessionSubmit;
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};

pub enum BackendMsg {
    ServerReady {
        auto_discovered: bool,
        home_label: String,
    },
    ServerDiscoveryFailed(String),
    StateUpdated(Box<DeskState>),
    StateError(String),
    SelectSession(String),
    SessionTranscriptChanged(String),
    ThreadLoaded {
        session_id: String,
        result: Result<(String, String, Vec<ThreadItemView>, usize), String>,
    },
    MessageSent {
        session_id: String,
        result: Result<(), String>,
    },
    InboxActionResult(Result<(), String>),
    OpenNewSessionModal,
    SessionStarted(Result<StartSessionOutcome, String>),
    PtyConnecting {
        tab_id: u64,
    },
    PtyEvent {
        tab_id: u64,
        event: PtyEvent,
    },
    PtyAttachFailed {
        tab_id: u64,
        error: String,
    },
    DiffLoaded {
        session_id: String,
        result: Result<DiffResult, String>,
    },
}

pub enum PtyCommand {
    Input {
        tab_id: u64,
        data: String,
    },
    Resize {
        tab_id: u64,
        cols: u16,
        rows: u16,
    },
    AttachExisting {
        tab_id: u64,
        pty_id: String,
        slot_key: Option<String>,
        session_id: Option<String>,
        save_default: bool,
    },
    OpenNew {
        tab_id: u64,
        session_id: Option<String>,
        slot_key: Option<String>,
        save_default: bool,
    },
    DetachTab {
        tab_id: u64,
        remove_slot: Option<String>,
    },
    KillTab {
        tab_id: u64,
        remove_slot: Option<String>,
    },
    Shutdown,
}

pub struct BackendController {
    pub runtime: Arc<Runtime>,
    pub ui_tx: async_channel::Sender<BackendMsg>,
    pub pty_cmd_tx: mpsc::UnboundedSender<PtyCommand>,
    client_slot: Arc<Mutex<Option<DeskClient>>>,
    binding_store_slot: Arc<Mutex<Option<PtyBindingStore>>>,
    realtime_slot: Arc<Mutex<Option<RealtimeHandle>>>,
}

pub enum ResolvedConnection {
    Connected {
        client: DeskClient,
        auto_discovered: bool,
        state_file: Option<PathBuf>,
        home_label: String,
    },
    DiscoveryFailed {
        error: String,
    },
}

pub fn resolve_connection_sync(
    runtime: &Runtime,
    args: &Args,
) -> Result<ResolvedConnection> {
    let explicit_token = args.resolve_explicit_token()?;
    if let (Some(url), Some(token)) = (&args.url, &explicit_token) {
        let config = DeskConfig::new(url, token)?;
        let client = DeskClient::new(config)?;
        return Ok(ResolvedConnection::Connected {
            client,
            auto_discovered: false,
            state_file: args.state_file.clone(),
            home_label: url.clone(),
        });
    }

    match runtime.block_on(discover_local_desk(args.home.as_deref())) {
        Ok(discovered) => Ok(build_from_discovered(args, explicit_token, discovered)?),
        Err(err) => Ok(ResolvedConnection::DiscoveryFailed {
            error: err.to_string(),
        }),
    }
}

fn build_from_discovered(
    args: &Args,
    explicit_token: Option<String>,
    discovered: DiscoveredDesk,
) -> Result<ResolvedConnection> {
    let config = match (&args.url, explicit_token) {
        (Some(url), Some(token)) => DeskConfig::new(url, &token)?,
        (Some(url), None) => {
            DeskConfig::from_token_file(url, discovered.home_dir.join("install-token"))?
        }
        (None, _) => discovered.config,
    };
    let state_file = args
        .state_file
        .clone()
        .or(Some(discovered.default_state_file));
    let client = DeskClient::new(config)?;
    let home_label = format!(
        "auto: {} (pid {})",
        discovered.home_dir.display(),
        discovered.server_pid
    );
    Ok(ResolvedConnection::Connected {
        client,
        auto_discovered: true,
        state_file,
        home_label,
    })
}

impl BackendController {
    pub fn new(runtime: Arc<Runtime>, ui_tx: async_channel::Sender<BackendMsg>) -> Self {
        let (pty_cmd_tx, pty_cmd_rx) = mpsc::unbounded_channel();
        let client_slot = Arc::new(Mutex::new(None));
        let binding_store_slot = Arc::new(Mutex::new(None));
        let realtime_slot = Arc::new(Mutex::new(None));

        spawn_pty_loop(
            &runtime,
            pty_cmd_rx,
            client_slot.clone(),
            binding_store_slot.clone(),
            ui_tx.clone(),
        );

        Self {
            runtime,
            ui_tx,
            pty_cmd_tx,
            client_slot,
            binding_store_slot,
            realtime_slot,
        }
    }

    pub fn bind_store(&self, path: Option<&Path>) -> Result<()> {
        let store = match path {
            Some(p) => Some(PtyBindingStore::new(p)?),
            None => None,
        };
        *self.binding_store_slot.lock().expect("binding store") = store;
        Ok(())
    }

    pub fn binding_store(&self) -> Option<PtyBindingStore> {
        self.binding_store_slot.lock().expect("binding store").clone()
    }

    pub fn connect_client(&self, client: DeskClient) {
        *self.client_slot.lock().expect("client slot") = Some(client.clone());
        let old_rt = self.realtime_slot.lock().expect("realtime slot").take();
        let rt_slot = self.realtime_slot.clone();
        let tx = self.ui_tx.clone();

        self.runtime.spawn(async move {
            if let Some(prev) = old_rt {
                prev.shutdown().await;
            }
            start_realtime_on(client, rt_slot, tx).await;
        });
    }

    pub fn retry_discovery(&self, args: Args) {
        let tx = self.ui_tx.clone();
        let client_slot = self.client_slot.clone();
        let store_slot = self.binding_store_slot.clone();
        let rt_slot = self.realtime_slot.clone();

        self.runtime.spawn(async move {
            let explicit_token = match args.resolve_explicit_token() {
                Ok(t) => t,
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ServerDiscoveryFailed(err.to_string()))
                        .await;
                    return;
                }
            };
            match discover_local_desk(args.home.as_deref()).await {
                Ok(discovered) => match build_from_discovered(&args, explicit_token, discovered) {
                    Ok(ResolvedConnection::Connected {
                        client,
                        auto_discovered,
                        state_file,
                        home_label,
                    }) => {
                        if let Some(p) = state_file
                            && let Ok(store) = PtyBindingStore::new(p)
                        {
                            *store_slot.lock().expect("binding store") = Some(store);
                        }
                        *client_slot.lock().expect("client slot") = Some(client.clone());
                        let _ = tx
                            .send(BackendMsg::ServerReady {
                                auto_discovered,
                                home_label,
                            })
                            .await;
                        start_realtime_on(client, rt_slot, tx).await;
                    }
                    Ok(ResolvedConnection::DiscoveryFailed { error }) => {
                        let _ = tx.send(BackendMsg::ServerDiscoveryFailed(error)).await;
                    }
                    Err(err) => {
                        let _ = tx
                            .send(BackendMsg::ServerDiscoveryFailed(err.to_string()))
                            .await;
                    }
                },
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ServerDiscoveryFailed(err.to_string()))
                        .await;
                }
            }
        });
    }

    pub fn request_diff(&self, session_id: String, scope: DiffScope) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_session_diff(&session_id, &scope)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::DiffLoaded {
                    session_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn request_thread(&self, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_session_snapshot(&session_id, None)
                .await
                .map(|snap| {
                    let title = snap
                        .session
                        .title
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| snap.session.purpose.clone());
                    let title = if title.is_empty() {
                        snap.session.id.clone()
                    } else {
                        title
                    };
                    let status = format!("{:?}", snap.session.status).to_lowercase();
                    let raw_item_count = snap.items.len();
                    let views = build_thread_items(&snap);
                    (title, status, views, raw_item_count)
                })
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ThreadLoaded {
                    session_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn send_message(&self, session_id: String, text: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .send_session_message(&session_id, &text, WhenBusy::Queue)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::MessageSent {
                    session_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn interrupt_session(&self, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            if let Err(err) = client.interrupt_session(&session_id).await {
                let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
            }
        });
    }

    pub fn stop_session(&self, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            if let Err(err) = client.stop_session(&session_id).await {
                let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
            }
        });
    }

    pub fn decide_inbox(&self, item: InboxItemView, approve: bool) {
        if item.is_af_managed() {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult(Err(
                "af: inbox items are read-only and governed by af verbs".to_string(),
            )));
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = if let (Some(sid), Some(req_id)) = (&item.session_id, &item.request_id) {
                let decision = if approve {
                    ApprovalDecision::AllowOnce
                } else {
                    ApprovalDecision::Deny
                };
                client
                    .respond_session_request(
                        sid,
                        req_id,
                        RuntimeResponse::Approval {
                            decision,
                            message: None,
                            decided_by: Some(ApprovalDecider::User),
                        },
                    )
                    .await
                    .map_err(|e| e.to_string())
            } else {
                client
                    .resolve_inbox_item(&item.id, serde_json::json!({ "approved": approve }))
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            };
            let _ = tx.send(BackendMsg::InboxActionResult(res)).await;
        });
    }

    pub fn dismiss_inbox(&self, id: String) {
        if id.starts_with("af:") {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult(Err(
                "af: inbox items are read-only and cannot be dismissed".to_string(),
            )));
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .dismiss_inbox_items(vec![id], None)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::InboxActionResult(res)).await;
        });
    }

    pub fn start_session(&self, submit: NewSessionSubmit) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionStarted(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let req = StartSessionRequest {
                project_id: submit.project_id,
                provider: submit.provider,
                purpose: None,
                title: None,
                text: Some(submit.text),
                create_worktree: Some(submit.create_worktree),
            };
            let res = client.start_session(&req).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::SessionStarted(res)).await;
        });
    }

    pub fn shutdown(&self) {
        let _ = self.pty_cmd_tx.send(PtyCommand::Shutdown);
        if let Some(handle) = self.realtime_slot.lock().expect("realtime slot").take() {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
    }
}

async fn start_realtime_on(
    client: DeskClient,
    rt_slot: Arc<Mutex<Option<RealtimeHandle>>>,
    tx: async_channel::Sender<BackendMsg>,
) {
    match RealtimeClient::new(client).start().await {
        Ok(handle) => {
            let mut state_rx = handle.state();
            let mut notice_rx = handle.subscribe_notices();
            {
                let initial = state_rx.borrow().clone();
                let _ = tx.send(BackendMsg::StateUpdated(Box::new(initial))).await;
            }
            *rt_slot.lock().expect("realtime slot") = Some(handle);
            let tx_notices = tx.clone();
            tokio::spawn(async move {
                loop {
                    match notice_rx.recv().await {
                        Ok(RealtimeNotice::SessionTranscriptChanged { session_id }) => {
                            let _ = tx_notices
                                .send(BackendMsg::SessionTranscriptChanged(session_id))
                                .await;
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            while state_rx.changed().await.is_ok() {
                let next = state_rx.borrow().clone();
                if tx.send(BackendMsg::StateUpdated(Box::new(next))).await.is_err() {
                    break;
                }
            }
        }
        Err(err) => {
            let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
        }
    }
}

fn spawn_pty_loop(
    runtime: &Runtime,
    mut pty_cmd_rx: mpsc::UnboundedReceiver<PtyCommand>,
    client_slot: Arc<Mutex<Option<DeskClient>>>,
    binding_store_slot: Arc<Mutex<Option<PtyBindingStore>>>,
    ui_tx: async_channel::Sender<BackendMsg>,
) {
    runtime.spawn(async move {
        let mut active_ptys: HashMap<u64, PtyClient> = HashMap::new();
        let mut tab_dims: HashMap<u64, (u16, u16)> = HashMap::new();

        while let Some(cmd) = pty_cmd_rx.recv().await {
            match cmd {
                PtyCommand::Input { tab_id, data } => {
                    if let Some(pty) = active_ptys.get(&tab_id) {
                        let _ = pty.send_input(data);
                    }
                }
                PtyCommand::Resize { tab_id, cols, rows } => {
                    tab_dims.insert(tab_id, (cols, rows));
                    if let Some(pty) = active_ptys.get(&tab_id) {
                        let _ = pty.resize(cols, rows);
                    }
                }
                PtyCommand::AttachExisting {
                    tab_id,
                    pty_id,
                    slot_key,
                    session_id,
                    save_default,
                } => {
                    let Some(client) = client_slot.lock().expect("client").clone() else {
                        let _ = ui_tx
                            .send(BackendMsg::PtyAttachFailed {
                                tab_id,
                                error: "Not connected to Desk server".to_string(),
                            })
                            .await;
                        continue;
                    };
                    if let Some(prev) = active_ptys.remove(&tab_id) {
                        prev.detach().await;
                    }
                    let (cols, rows) = tab_dims.get(&tab_id).copied().unwrap_or((100, 30));
                    let _ = ui_tx.send(BackendMsg::PtyConnecting { tab_id }).await;
                    match PtyClient::attach_existing(&client, &pty_id, cols, rows).await {
                        Ok((pty, rx)) => {
                            persist_tab_binding(
                                &binding_store_slot,
                                &pty.info().pty_id,
                                slot_key.as_deref(),
                                session_id.as_deref(),
                                save_default,
                            );
                            active_ptys.insert(tab_id, pty);
                            forward_pty_events(tab_id, rx, ui_tx.clone());
                        }
                        Err(err) => {
                            let _ = ui_tx
                                .send(BackendMsg::PtyAttachFailed {
                                    tab_id,
                                    error: err.to_string(),
                                })
                                .await;
                        }
                    }
                }
                PtyCommand::OpenNew {
                    tab_id,
                    session_id,
                    slot_key,
                    save_default,
                } => {
                    let Some(client) = client_slot.lock().expect("client").clone() else {
                        let _ = ui_tx
                            .send(BackendMsg::PtyAttachFailed {
                                tab_id,
                                error: "Not connected to Desk server".to_string(),
                            })
                            .await;
                        continue;
                    };
                    if let Some(prev) = active_ptys.remove(&tab_id) {
                        prev.detach().await;
                    }
                    let (cols, rows) = tab_dims.get(&tab_id).copied().unwrap_or((100, 30));
                    let _ = ui_tx.send(BackendMsg::PtyConnecting { tab_id }).await;
                    match PtyClient::open_new(&client, session_id.as_deref(), cols, rows).await {
                        Ok((pty, rx)) => {
                            persist_tab_binding(
                                &binding_store_slot,
                                &pty.info().pty_id,
                                slot_key.as_deref(),
                                session_id.as_deref(),
                                save_default,
                            );
                            active_ptys.insert(tab_id, pty);
                            forward_pty_events(tab_id, rx, ui_tx.clone());
                        }
                        Err(err) => {
                            let _ = ui_tx
                                .send(BackendMsg::PtyAttachFailed {
                                    tab_id,
                                    error: err.to_string(),
                                })
                                .await;
                        }
                    }
                }
                PtyCommand::DetachTab {
                    tab_id,
                    remove_slot,
                } => {
                    if let Some(pty) = active_ptys.remove(&tab_id) {
                        pty.detach().await;
                    }
                    if let Some(slot) = remove_slot
                        && let Some(store) = binding_store_slot.lock().expect("store").clone()
                    {
                        let _ = store.remove(&slot);
                    }
                }
                PtyCommand::KillTab {
                    tab_id,
                    remove_slot,
                } => {
                    if let Some(pty) = active_ptys.remove(&tab_id) {
                        let _ = pty.kill();
                    }
                    if let Some(slot) = remove_slot
                        && let Some(store) = binding_store_slot.lock().expect("store").clone()
                    {
                        let _ = store.remove(&slot);
                    }
                }
                PtyCommand::Shutdown => {
                    for (_, pty) in active_ptys.drain() {
                        pty.detach().await;
                    }
                    break;
                }
            }
        }
    });
}

fn persist_tab_binding(
    store_slot: &Arc<Mutex<Option<PtyBindingStore>>>,
    pty_id: &str,
    slot_key: Option<&str>,
    session_id: Option<&str>,
    save_default: bool,
) {
    let Some(store) = store_slot.lock().expect("store").clone() else {
        return;
    };
    let binding = PtyBinding {
        pty_id: pty_id.to_string(),
        session_id: session_id.map(str::to_string),
        updated_at: None,
    };
    if let Some(slot) = slot_key {
        let _ = store.set(slot, binding.clone());
    }
    if save_default {
        let _ = store.set("default", binding);
    }
}

fn forward_pty_events(
    tab_id: u64,
    mut rx: mpsc::UnboundedReceiver<PtyEvent>,
    ui_tx: async_channel::Sender<BackendMsg>,
) {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if ui_tx
                .send(BackendMsg::PtyEvent { tab_id, event })
                .await
                .is_err()
            {
                break;
            }
        }
    });
}

pub fn build_thread_items(snap: &SessionSnapshot) -> Vec<ThreadItemView> {
    let mut out = Vec::new();
    let mut items_by_turn: HashMap<&str, Vec<&desk_protocol::ItemRecord>> = HashMap::new();
    for rec in &snap.items {
        items_by_turn
            .entry(rec.turn_id.as_str())
            .or_default()
            .push(rec);
    }
    for group in items_by_turn.values_mut() {
        group.sort_by_key(|r| r.position);
    }

    for (ix, turn) in snap.turns.iter().enumerate() {
        out.push(ThreadItemView {
            id: format!("turn-{}", turn.id),
            badge: format!("TURN {}", ix + 1),
            role_kind: ThreadRoleKind::TurnHeader,
            body: format!("turn {} ({:?})", turn.id, turn.status).to_lowercase(),
            meta: Some(turn.started_at.clone()),
        });
        if let Some(records) = items_by_turn.remove(turn.id.as_str()) {
            for rec in records {
                out.push(item_to_view(rec));
            }
        }
    }

    let mut remaining: Vec<&desk_protocol::ItemRecord> =
        items_by_turn.into_values().flatten().collect();
    remaining.sort_by_key(|r| r.position);
    for rec in remaining {
        out.push(item_to_view(rec));
    }
    out
}

fn item_to_view(rec: &desk_protocol::ItemRecord) -> ThreadItemView {
    let status = rec
        .item
        .status()
        .map(|s| format!("{s:?}").to_lowercase());
    let id = rec
        .item
        .id()
        .unwrap_or("item")
        .to_string();

    match &rec.item {
        Item::UserMessage(u) => ThreadItemView {
            id,
            badge: "USER".to_string(),
            role_kind: ThreadRoleKind::User,
            body: u.input.text.clone(),
            meta: status,
        },
        Item::AssistantMessage(a) => ThreadItemView {
            id,
            badge: "ASSISTANT".to_string(),
            role_kind: ThreadRoleKind::Assistant,
            body: a.text.clone(),
            meta: status,
        },
        Item::Reasoning(r) => ThreadItemView {
            id,
            badge: "THINKING".to_string(),
            role_kind: ThreadRoleKind::Other,
            body: r.summary.clone().unwrap_or_else(|| r.text.clone()),
            meta: status,
        },
        Item::ToolCall(t) => {
            let detail = t
                .title
                .clone()
                .or_else(|| t.command.clone())
                .or_else(|| t.path.clone())
                .or_else(|| t.output.as_ref().map(|o| o.text.clone()))
                .unwrap_or_else(|| t.tool_name.clone());
            ThreadItemView {
                id,
                badge: format!("TOOL · {}", t.tool_name),
                role_kind: ThreadRoleKind::Tool,
                body: detail,
                meta: status,
            }
        }
        Item::Plan(p) => ThreadItemView {
            id,
            badge: "PLAN".to_string(),
            role_kind: ThreadRoleKind::Other,
            body: p.text.clone(),
            meta: status,
        },
        Item::Error(e) => ThreadItemView {
            id,
            badge: "ERROR".to_string(),
            role_kind: ThreadRoleKind::Error,
            body: e.error.message.clone(),
            meta: status,
        },
        Item::Notice(n) => ThreadItemView {
            id,
            badge: format!("NOTICE · {}", n.level),
            role_kind: ThreadRoleKind::Other,
            body: n.message.clone(),
            meta: status,
        },
        Item::Other(v) => ThreadItemView {
            id,
            badge: rec.item.kind_name().to_uppercase(),
            role_kind: ThreadRoleKind::Other,
            body: v.to_string(),
            meta: status,
        },
    }
}
