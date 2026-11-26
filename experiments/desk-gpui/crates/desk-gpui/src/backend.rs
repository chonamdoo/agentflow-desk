use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use desk_protocol::{
    ApprovalDecider, ApprovalDecision, BotPatchRequest, BotRunSummary, BotSummary, DeskClient,
    DeskConfig, DeskState, DiffResult, DiffScope, DiscoveredDesk, Item, PtyBinding,
    PtyBindingStore, PtyClient, PtyEvent, RealtimeClient, RealtimeHandle, RealtimeNotice,
    RuntimeResponse, SessionSnapshot, StartSessionOutcome, StartSessionRequest, WalkthroughGraph,
    WhenBusy,
};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};

use crate::cli::Args;
use crate::inbox_pane::InboxItemView;
use crate::new_session_modal::NewSessionSubmit;
use crate::server_host::{ManagedDeskServer, ServerLaunchOptions, ensure_local_desk_running};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};

pub enum BackendMsg {
    ServerReady {
        auto_discovered: bool,
        home_label: String,
    },
    ServerDiscoveryFailed(String),
    StateUpdated(Box<DeskState>),
    StateError(String),
    RealtimeResynced,
    SelectSession(String),
    SessionTranscriptChanged(String),
    ThreadLoaded {
        session_id: String,
        generation: u64,
        result: Result<(String, String, Vec<ThreadItemView>, usize), String>,
    },
    MessageSent {
        session_id: String,
        draft: String,
        result: Result<(), String>,
    },
    InboxActionResult(Result<(), String>),
    OpenNewSessionModal,
    SessionStarted(Result<StartSessionOutcome, String>),
    RetryTerminalTab(u64),
    PtyConnecting {
        tab_id: u64,
        attach_gen: u64,
    },
    PtyEvent {
        tab_id: u64,
        attach_gen: u64,
        event: PtyEvent,
    },
    PtyAttachFailed {
        tab_id: u64,
        attach_gen: u64,
        error: String,
    },
    PtyKillCompleted {
        tab_id: u64,
        error: Option<String>,
    },
    DiffLoaded {
        session_id: String,
        generation: u64,
        result: Result<DiffResult, String>,
    },
    SelectBot(String),
    BotsLoaded {
        estop: bool,
        bots: Vec<BotSummary>,
    },
    BotScopeLoaded {
        bot_id: String,
        runs: Vec<BotRunSummary>,
        walkthrough: Option<WalkthroughGraph>,
    },
    BotsBusy(bool),
    BotsError(Option<String>),
    BotsActionResult(Result<(), String>),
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
        attach_gen: u64,
        pty_id: String,
        slot_key: Option<String>,
        session_id: Option<String>,
        save_default: bool,
    },
    OpenNew {
        tab_id: u64,
        attach_gen: u64,
        session_id: Option<String>,
        slot_key: Option<String>,
        save_default: bool,
    },
    DetachTab {
        tab_id: u64,
        attach_gen: u64,
        remove_slot: Option<String>,
    },
    KillTab {
        tab_id: u64,
        attach_gen: u64,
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
    managed_server_slot: Arc<Mutex<Option<ManagedDeskServer>>>,
    active_bot_slot: Arc<Mutex<Option<String>>>,
}

pub struct ConnectedDesk {
    pub client: DeskClient,
    pub auto_discovered: bool,
    pub state_file: Option<PathBuf>,
    pub home_label: String,
    pub managed_server: Option<ManagedDeskServer>,
}

pub enum ResolvedConnection {
    Connected(Box<ConnectedDesk>),
    DiscoveryFailed { error: String },
}

fn launch_options_from_args(args: &Args) -> ServerLaunchOptions {
    ServerLaunchOptions {
        home: args.home.clone(),
        server_entry: args.server_entry.clone(),
        node_bin: args.node_bin.clone(),
        autostart: !args.no_autostart,
    }
}

fn format_discovered_server_label(home_dir: &Path, managed_pid: Option<u32>) -> String {
    match managed_pid {
        Some(pid) => format!("standalone: {} (pid {pid})", home_dir.display()),
        None => format!("auto: {}", home_dir.display()),
    }
}

pub fn resolve_connection_sync(runtime: &Runtime, args: &Args) -> Result<ResolvedConnection> {
    let explicit_token = args.resolve_explicit_token()?;
    if let (Some(url), Some(token)) = (&args.url, &explicit_token) {
        let config = DeskConfig::new(url, token)?;
        let client = DeskClient::new(config)?;
        return Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
            client,
            auto_discovered: false,
            state_file: args.state_file.clone(),
            home_label: url.clone(),
            managed_server: None,
        })));
    }

    let launch_opts = launch_options_from_args(args);
    match runtime.block_on(ensure_local_desk_running(&launch_opts)) {
        Ok((discovered, managed_server)) => Ok(build_from_discovered(
            args,
            explicit_token,
            discovered,
            managed_server,
        )?),
        Err(err) => Ok(ResolvedConnection::DiscoveryFailed {
            error: err.to_string(),
        }),
    }
}

fn build_from_discovered(
    args: &Args,
    explicit_token: Option<String>,
    discovered: DiscoveredDesk,
    managed_server: Option<ManagedDeskServer>,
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
    let home_label = format_discovered_server_label(
        &discovered.home_dir,
        managed_server.as_ref().map(ManagedDeskServer::pid),
    );
    Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
        client,
        auto_discovered: true,
        state_file,
        home_label,
        managed_server,
    })))
}

impl BackendController {
    pub fn new(runtime: Arc<Runtime>, ui_tx: async_channel::Sender<BackendMsg>) -> Self {
        let (pty_cmd_tx, pty_cmd_rx) = mpsc::unbounded_channel();
        let client_slot = Arc::new(Mutex::new(None));
        let binding_store_slot = Arc::new(Mutex::new(None));
        let realtime_slot = Arc::new(Mutex::new(None));
        let managed_server_slot = Arc::new(Mutex::new(None));
        let active_bot_slot = Arc::new(Mutex::new(None));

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
            managed_server_slot,
            active_bot_slot,
        }
    }

    pub fn set_managed_server(&self, server: Option<ManagedDeskServer>) {
        let prev = {
            let mut guard = self
                .managed_server_slot
                .lock()
                .expect("managed server slot");
            std::mem::replace(&mut *guard, server)
        };
        if let Some(mut old) = prev {
            old.shutdown();
        }
    }

    pub fn shutdown_managed_server(&self) {
        let managed = self
            .managed_server_slot
            .lock()
            .expect("managed server slot")
            .take();
        if let Some(mut server) = managed {
            server.shutdown();
        }
    }

    pub fn current_base_url(&self) -> Option<String> {
        let guard = self.client_slot.lock().expect("client slot");
        let client = guard.as_ref()?;
        Some(
            client
                .config()
                .base_url()
                .as_str()
                .trim_end_matches('/')
                .to_string(),
        )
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
        self.binding_store_slot
            .lock()
            .expect("binding store")
            .clone()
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
        let managed_slot = self.managed_server_slot.clone();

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
            let resolved = if let (Some(url), Some(token)) = (&args.url, &explicit_token) {
                DeskConfig::new(url, token)
                    .and_then(DeskClient::new)
                    .map(|client| {
                        ResolvedConnection::Connected(Box::new(ConnectedDesk {
                            client,
                            auto_discovered: false,
                            state_file: args.state_file.clone(),
                            home_label: url.clone(),
                            managed_server: None,
                        }))
                    })
                    .map_err(anyhow::Error::new)
            } else {
                let launch_opts = launch_options_from_args(&args);
                match ensure_local_desk_running(&launch_opts).await {
                    Ok((discovered, managed_server)) => {
                        build_from_discovered(&args, explicit_token, discovered, managed_server)
                    }
                    Err(err) => Err(err),
                }
            };
            match resolved {
                Ok(ResolvedConnection::Connected(conn)) => {
                    let ConnectedDesk {
                        client,
                        auto_discovered,
                        state_file,
                        home_label,
                        managed_server,
                    } = *conn;
                    let prev_managed = {
                        let mut guard = managed_slot.lock().expect("managed server slot");
                        std::mem::replace(&mut *guard, managed_server)
                    };
                    if let Some(mut old) = prev_managed {
                        let _ = tokio::task::spawn_blocking(move || old.shutdown()).await;
                    }
                    if let Some(p) = state_file
                        && let Ok(store) = PtyBindingStore::new(p)
                    {
                        *store_slot.lock().expect("binding store") = Some(store);
                    }
                    *client_slot.lock().expect("client slot") = Some(client.clone());
                    let old_rt = rt_slot.lock().expect("realtime slot").take();
                    if let Some(prev) = old_rt {
                        prev.shutdown().await;
                    }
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
            }
        });
    }

    pub fn request_diff(&self, session_id: String, generation: u64, scope: DiffScope) {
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
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn request_thread(&self, session_id: String, generation: u64) {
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
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn send_message(&self, session_id: String, text: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::MessageSent {
                session_id,
                draft: text,
                result: Err("Not connected to Desk server".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let draft = text.clone();
        self.runtime.spawn(async move {
            let res = client
                .send_session_message(&session_id, &text, WhenBusy::Queue)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::MessageSent {
                    session_id,
                    draft,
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

    pub fn refresh_bots(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        self.runtime.spawn(async move {
            if let Err(err) = fetch_and_emit_bots(&client, &active_bot_slot, &tx).await {
                let _ = tx.send(BackendMsg::BotsError(Some(err))).await;
            }
        });
    }

    pub fn load_bot_scope(&self, bot_id: String) {
        *self.active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            if let Err(err) = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await {
                let _ = tx.send(BackendMsg::BotsError(Some(err))).await;
            }
        });
    }

    pub fn run_bot_prompt(&self, bot_id: String, prompt: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        *self.active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.create_bot_run(&bot_id, &prompt, None).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn toggle_bot_state(&self, bot_id: String, next_state: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let patch = BotPatchRequest {
                state: Some(next_state),
                ..Default::default()
            };
            let result = match client.patch_bot(&bot_id, &patch).await {
                Ok(_) => fetch_and_emit_bots(&client, &active_bot_slot, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn toggle_bots_estop(&self, active: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.set_bots_estop(active).await {
                Ok(_) => fetch_and_emit_bots(&client, &active_bot_slot, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn shutdown(&self) {
        let _ = self.pty_cmd_tx.send(PtyCommand::Shutdown);
        if let Some(handle) = self.realtime_slot.lock().expect("realtime slot").take() {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
        self.shutdown_managed_server();
    }
}

impl Drop for BackendController {
    fn drop(&mut self) {
        self.shutdown_managed_server();
    }
}

async fn fetch_and_emit_bots(
    client: &DeskClient,
    active_bot_slot: &Arc<Mutex<Option<String>>>,
    tx: &async_channel::Sender<BackendMsg>,
) -> std::result::Result<(), String> {
    let (status_res, bots_res) = tokio::join!(client.get_bots_status(), client.list_bots());
    let status = status_res.map_err(|e| e.to_string())?;
    let bots = bots_res.map_err(|e| e.to_string())?;

    let target_bot_id = {
        let mut slot = active_bot_slot.lock().expect("active bot slot");
        let chosen = slot
            .as_ref()
            .filter(|id| bots.iter().any(|b| &b.bot_id == *id))
            .cloned()
            .or_else(|| {
                bots.iter()
                    .find(|b| b.is_primary())
                    .map(|b| b.bot_id.clone())
            })
            .or_else(|| bots.first().map(|b| b.bot_id.clone()));
        *slot = chosen.clone();
        chosen
    };

    let _ = tx
        .send(BackendMsg::BotsLoaded {
            estop: status.estop,
            bots,
        })
        .await;

    if let Some(bot_id) = target_bot_id {
        fetch_and_emit_bot_scope(client, &bot_id, tx).await?;
    }
    Ok(())
}

async fn fetch_and_emit_bot_scope(
    client: &DeskClient,
    bot_id: &str,
    tx: &async_channel::Sender<BackendMsg>,
) -> std::result::Result<(), String> {
    let (runs_res, walkthrough_res) = tokio::join!(
        client.list_bot_runs(bot_id),
        client.get_bot_walkthrough(bot_id)
    );
    let runs = runs_res.map_err(|e| e.to_string())?;
    let walkthrough = walkthrough_res.ok();
    let _ = tx
        .send(BackendMsg::BotScopeLoaded {
            bot_id: bot_id.to_string(),
            runs,
            walkthrough,
        })
        .await;
    Ok(())
}

pub fn is_allowed_local_browser_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let rest = if let Some(after) = trimmed.strip_prefix("http://127.0.0.1:") {
        after
    } else if let Some(after) = trimmed.strip_prefix("http://localhost:") {
        after
    } else {
        return false;
    };
    let authority_tail = match rest.find(['/', '?', '#']) {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    if authority_tail.is_empty() || !authority_tail.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(authority_tail.parse::<u16>(), Ok(port) if port > 0)
}

pub fn open_in_browser(url: &str) -> Result<()> {
    let trimmed = url.trim();
    if !is_allowed_local_browser_url(trimmed) {
        bail!("refusing to open non-local URL in browser");
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|err| anyhow::anyhow!("failed to open browser: {err}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("open_in_browser is only supported on macOS");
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
                        Ok(RealtimeNotice::Resynced { .. }) => {
                            let _ = tx_notices.send(BackendMsg::RealtimeResynced).await;
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            while state_rx.changed().await.is_ok() {
                let next = state_rx.borrow().clone();
                if tx
                    .send(BackendMsg::StateUpdated(Box::new(next)))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
        Err(err) => {
            let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
        }
    }
}

struct ActivePtyEntry {
    client: PtyClient,
    done_rx: Arc<AsyncMutex<Option<oneshot::Receiver<()>>>>,
}

fn spawn_pty_loop(
    runtime: &Runtime,
    mut pty_cmd_rx: mpsc::UnboundedReceiver<PtyCommand>,
    client_slot: Arc<Mutex<Option<DeskClient>>>,
    binding_store_slot: Arc<Mutex<Option<PtyBindingStore>>>,
    ui_tx: async_channel::Sender<BackendMsg>,
) {
    runtime.spawn(async move {
        let active_ptys: Arc<AsyncMutex<HashMap<u64, ActivePtyEntry>>> =
            Arc::new(AsyncMutex::new(HashMap::new()));
        let latest_gens: Arc<AsyncMutex<HashMap<u64, u64>>> =
            Arc::new(AsyncMutex::new(HashMap::new()));
        let tab_dims: Arc<AsyncMutex<HashMap<u64, (u16, u16)>>> =
            Arc::new(AsyncMutex::new(HashMap::new()));
        let mut resize_tasks: HashMap<u64, tokio::task::JoinHandle<()>> = HashMap::new();

        while let Some(cmd) = pty_cmd_rx.recv().await {
            match cmd {
                PtyCommand::Input { tab_id, data } => {
                    let ptys = active_ptys.lock().await;
                    if let Some(entry) = ptys.get(&tab_id) {
                        let _ = entry.client.send_input(data);
                    }
                }
                PtyCommand::Resize { tab_id, cols, rows } => {
                    {
                        let mut dims = tab_dims.lock().await;
                        if dims.get(&tab_id).copied() == Some((cols, rows)) {
                            continue;
                        }
                        dims.insert(tab_id, (cols, rows));
                    }
                    if let Some(handle) = resize_tasks.remove(&tab_id) {
                        handle.abort();
                    }
                    let ptys_clone = active_ptys.clone();
                    let dims_clone = tab_dims.clone();
                    resize_tasks.insert(
                        tab_id,
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            let Some((c, r)) = dims_clone.lock().await.get(&tab_id).copied() else {
                                return;
                            };
                            let ptys = ptys_clone.lock().await;
                            if let Some(entry) = ptys.get(&tab_id) {
                                let _ = entry.client.resize(c, r);
                            }
                        }),
                    );
                }
                PtyCommand::AttachExisting {
                    tab_id,
                    attach_gen,
                    pty_id,
                    slot_key,
                    session_id,
                    save_default,
                } => {
                    latest_gens.lock().await.insert(tab_id, attach_gen);
                    if let Some(prev) = active_ptys.lock().await.remove(&tab_id) {
                        tokio::spawn(async move {
                            prev.client.detach().await;
                        });
                    }
                    let Some(client) = client_slot.lock().expect("client").clone() else {
                        let _ = ui_tx
                            .send(BackendMsg::PtyAttachFailed {
                                tab_id,
                                attach_gen,
                                error: "Not connected to Desk server".to_string(),
                            })
                            .await;
                        continue;
                    };
                    let active_ptys_ref = active_ptys.clone();
                    let latest_gens_ref = latest_gens.clone();
                    let dims_ref = tab_dims.clone();
                    let store_ref = binding_store_slot.clone();
                    let tx_ref = ui_tx.clone();
                    tokio::spawn(async move {
                        let _ = tx_ref
                            .send(BackendMsg::PtyConnecting { tab_id, attach_gen })
                            .await;
                        let (cols, rows) = dims_ref
                            .lock()
                            .await
                            .get(&tab_id)
                            .copied()
                            .unwrap_or((100, 30));
                        match PtyClient::attach_existing(&client, &pty_id, cols, rows).await {
                            Ok((pty, rx)) => {
                                if latest_gens_ref.lock().await.get(&tab_id).copied()
                                    != Some(attach_gen)
                                {
                                    pty.detach().await;
                                    return;
                                }
                                persist_tab_binding(
                                    &store_ref,
                                    &pty.info().pty_id,
                                    slot_key.as_deref(),
                                    session_id.as_deref(),
                                    save_default,
                                );
                                let (done_tx, done_rx) = oneshot::channel();
                                active_ptys_ref.lock().await.insert(
                                    tab_id,
                                    ActivePtyEntry {
                                        client: pty,
                                        done_rx: Arc::new(AsyncMutex::new(Some(done_rx))),
                                    },
                                );
                                forward_pty_events(tab_id, attach_gen, rx, tx_ref, done_tx);
                            }
                            Err(err) => {
                                if latest_gens_ref.lock().await.get(&tab_id).copied()
                                    == Some(attach_gen)
                                {
                                    let _ = tx_ref
                                        .send(BackendMsg::PtyAttachFailed {
                                            tab_id,
                                            attach_gen,
                                            error: err.to_string(),
                                        })
                                        .await;
                                }
                            }
                        }
                    });
                }
                PtyCommand::OpenNew {
                    tab_id,
                    attach_gen,
                    session_id,
                    slot_key,
                    save_default,
                } => {
                    latest_gens.lock().await.insert(tab_id, attach_gen);
                    if let Some(prev) = active_ptys.lock().await.remove(&tab_id) {
                        tokio::spawn(async move {
                            prev.client.detach().await;
                        });
                    }
                    let Some(client) = client_slot.lock().expect("client").clone() else {
                        let _ = ui_tx
                            .send(BackendMsg::PtyAttachFailed {
                                tab_id,
                                attach_gen,
                                error: "Not connected to Desk server".to_string(),
                            })
                            .await;
                        continue;
                    };
                    let active_ptys_ref = active_ptys.clone();
                    let latest_gens_ref = latest_gens.clone();
                    let dims_ref = tab_dims.clone();
                    let store_ref = binding_store_slot.clone();
                    let tx_ref = ui_tx.clone();
                    tokio::spawn(async move {
                        let _ = tx_ref
                            .send(BackendMsg::PtyConnecting { tab_id, attach_gen })
                            .await;
                        let (cols, rows) = dims_ref
                            .lock()
                            .await
                            .get(&tab_id)
                            .copied()
                            .unwrap_or((100, 30));
                        match PtyClient::open_new(&client, session_id.as_deref(), cols, rows).await
                        {
                            Ok((pty, rx)) => {
                                if latest_gens_ref.lock().await.get(&tab_id).copied()
                                    != Some(attach_gen)
                                {
                                    pty.detach().await;
                                    return;
                                }
                                persist_tab_binding(
                                    &store_ref,
                                    &pty.info().pty_id,
                                    slot_key.as_deref(),
                                    session_id.as_deref(),
                                    save_default,
                                );
                                let (done_tx, done_rx) = oneshot::channel();
                                active_ptys_ref.lock().await.insert(
                                    tab_id,
                                    ActivePtyEntry {
                                        client: pty,
                                        done_rx: Arc::new(AsyncMutex::new(Some(done_rx))),
                                    },
                                );
                                forward_pty_events(tab_id, attach_gen, rx, tx_ref, done_tx);
                            }
                            Err(err) => {
                                if latest_gens_ref.lock().await.get(&tab_id).copied()
                                    == Some(attach_gen)
                                {
                                    let _ = tx_ref
                                        .send(BackendMsg::PtyAttachFailed {
                                            tab_id,
                                            attach_gen,
                                            error: err.to_string(),
                                        })
                                        .await;
                                }
                            }
                        }
                    });
                }
                PtyCommand::DetachTab {
                    tab_id,
                    attach_gen,
                    remove_slot,
                } => {
                    latest_gens.lock().await.insert(tab_id, attach_gen);
                    tab_dims.lock().await.remove(&tab_id);
                    if let Some(handle) = resize_tasks.remove(&tab_id) {
                        handle.abort();
                    }
                    if let Some(entry) = active_ptys.lock().await.remove(&tab_id) {
                        tokio::spawn(async move {
                            entry.client.detach().await;
                        });
                    }
                    if let Some(slot) = remove_slot
                        && let Some(store) = binding_store_slot.lock().expect("store").clone()
                    {
                        let _ = store.remove(&slot);
                    }
                }
                PtyCommand::KillTab {
                    tab_id,
                    attach_gen,
                    remove_slot,
                } => {
                    latest_gens.lock().await.insert(tab_id, attach_gen);
                    if let Some(handle) = resize_tasks.remove(&tab_id) {
                        handle.abort();
                    }
                    let entry = active_ptys.lock().await.remove(&tab_id);
                    let store_ref = binding_store_slot.clone();
                    let tx_ref = ui_tx.clone();
                    tokio::spawn(async move {
                        let error = if let Some(entry) = entry {
                            match entry.client.kill() {
                                Ok(()) => {
                                    let done_rx = entry.done_rx.lock().await.take();
                                    if let Some(rx) = done_rx {
                                        let _ =
                                            tokio::time::timeout(Duration::from_secs(3), rx).await;
                                    }
                                    drop(entry.client);
                                    None
                                }
                                Err(err) => Some(err.to_string()),
                            }
                        } else {
                            None
                        };
                        if error.is_none()
                            && let Some(slot) = &remove_slot
                            && let Some(store) = store_ref.lock().expect("store").clone()
                        {
                            let _ = store.remove(slot);
                        }
                        let _ = tx_ref
                            .send(BackendMsg::PtyKillCompleted { tab_id, error })
                            .await;
                    });
                }
                PtyCommand::Shutdown => {
                    for (_, handle) in resize_tasks.drain() {
                        handle.abort();
                    }
                    let mut ptys = active_ptys.lock().await;
                    for (_, entry) in ptys.drain() {
                        entry.client.detach().await;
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
    attach_gen: u64,
    mut rx: mpsc::Receiver<PtyEvent>,
    ui_tx: async_channel::Sender<BackendMsg>,
    done_tx: oneshot::Sender<()>,
) {
    tokio::spawn(async move {
        let mut done = Some(done_tx);
        while let Some(event) = rx.recv().await {
            let is_terminal = matches!(event, PtyEvent::Exited { .. } | PtyEvent::Closed);
            if ui_tx
                .send(BackendMsg::PtyEvent {
                    tab_id,
                    attach_gen,
                    event,
                })
                .await
                .is_err()
            {
                break;
            }
            if is_terminal && let Some(tx) = done.take() {
                let _ = tx.send(());
            }
        }
        if let Some(tx) = done.take() {
            let _ = tx.send(());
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
    let status = rec.item.status().map(|s| format!("{s:?}").to_lowercase());
    let id = rec.item.id().unwrap_or("item").to_string();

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_loopback_http_urls_for_browser() {
        assert!(is_allowed_local_browser_url("http://127.0.0.1:4317"));
        assert!(is_allowed_local_browser_url("http://127.0.0.1:4317/bots"));
        assert!(is_allowed_local_browser_url(
            "http://localhost:4317/bots?tab=runs"
        ));

        assert!(!is_allowed_local_browser_url("https://127.0.0.1:4317"));
        assert!(!is_allowed_local_browser_url(
            "http://localhost:4317@evil.com/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://example.com:4317/bots"
        ));
        assert!(!is_allowed_local_browser_url("file:///etc/passwd"));
        assert!(!is_allowed_local_browser_url("http://127.0.0.1:0/bots"));
        assert!(!is_allowed_local_browser_url(
            "http://127.0.0.1:4317/bots\nfoo"
        ));
        assert!(open_in_browser("https://example.com").is_err());
    }

    #[test]
    fn formats_standalone_and_auto_server_labels() {
        let home = Path::new("/tmp/agentflow-desk");
        assert_eq!(
            format_discovered_server_label(home, Some(4242)),
            "standalone: /tmp/agentflow-desk (pid 4242)"
        );
        assert_eq!(
            format_discovered_server_label(home, None),
            "auto: /tmp/agentflow-desk"
        );
    }
}
