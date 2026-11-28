use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use desk_protocol::{
    AbortTarget, AccountLoginCommandResponse, AfAbortOutcome, AfCheckCompositionResponse,
    AfCompositionListResponse, AfProjectRemoveOutcome, AfSaveCompositionOutcome,
    AfSaveCompositionRequest, AfStartRunOutcome, AfStartRunRequest, ApprovalDecider,
    ApprovalDecision,
    BotApprovalCard, BotBrowserScreenshotEvent, BotBrowserStepEvent, BotBrowserWallEvent,
    BotBundlePreviewRequest, BotCapability, BotCapabilityInput, BotChannelBinding,
    BotChannelBindingMode, BotChatMessage, BotImportPreviewResponse, BotLinkPreviewRequest,
    BotPatchRequest, BotProviderBinding, BotProviderPreference, BotRoutineSummary, BotRunSummary,
    BotSummary, BotTemplatePreviewRequest, BotTemplatesResponse, ConnectionState,
    CreateBotRequest, CreateBotRoutineRequest, CreateBotWorkflowRequest,
    CreateProviderAccountRequest, CreateQaRequestBody, DeskClient, DeskConfig, DeskError, DeskState,
    DiffResult, DiffScope, DiscoveredDesk, ExternalConnectorKind, ExternalConnectorStatus,
    FactorySettings, GenUiBlock, HostMode, HostResumeResponse, HostStatusResponse,
    ImportBundleFile, InstallIntentPreview, Item, ItemStatus, McpCatalogEntry,
    McpMarketplaceCatalogResponse, McpMarketplaceInstallRequest, McpMarketplaceInstallView,
    McpMarketplacePreviewRequest, McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest,
    McpMarketplaceToggleRequest, McpServerTestResult, OAuthCompleteRequest, OAuthStartRequest,
    OAuthStartResponse, OutboundSendPreviewInput, PatchBotRoutineRequest, PatchBotWorkflowRequest,
    ProviderAccountsListResponse, ProviderFailoverEvent, ProjectAddFailure, PtyBinding,
    PtyBindingStore, PtyClient, PtyEvent, QaPlatform, QaRequest, RateLimitsResponse,
    RealtimeClient, RealtimeHandle, RealtimeNotice, RuntimeResponse, SendExecuteRequest,
    SessionSnapshot, StartSessionOutcome, StartSessionRequest, ToolCallItemFields, TurnStatus,
    UnifiedConnectorsResponse, UpdateProviderAccountRequest, UpdateSessionRequest,
    UpsertBotBindingRequest, UpsertConnectorRequest, WalkthroughGraph, WhenBusy,
    WorkflowDefinitionRecord, WorkflowDryRunResponse, WorkflowRunRecord,
    WorkflowRunStepsResponse, classify_project_remove_op, parse_af_abort_outcome,
    types::{SessionFileContentResponse, SessionFileListResponse, SessionGitStatusResponse},
};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};

use crate::bot_import_views::BotImportPreviewOutcome;

use crate::cli::Args;
use crate::inbox_pane::InboxItemView;
use crate::new_session_modal::NewSessionSubmit;
use crate::remote_attach::{ManagedSshTunnel, RemoteAttachOptions, connect_remote_desk};
use crate::server_host::{ManagedDeskServer, ServerLaunchOptions, ensure_local_desk_running};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionMode {
    Local {
        is_standalone: bool,
    },
    Remote {
        destination: String,
        instance_id: String,
        local_port: u16,
    },
}

impl ConnectionMode {
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote { .. })
    }

    pub fn remote_destination(&self) -> Option<&str> {
        match self {
            Self::Remote { destination, .. } => Some(destination),
            Self::Local { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddProjectSource {
    LocalFolder(String),
    GitClone(String),
    CleanupV1AndAdd(String),
}

pub enum BackendMsg {
    ServerReady {
        auto_discovered: bool,
        connection_mode: ConnectionMode,
        initial_host_mode: Option<HostMode>,
    },
    ServerDiscoveryFailed(String),
    RemoteTunnelExited {
        reason: String,
    },
    RemoteAttachFailed {
        destination: String,
        reason: String,
    },
    HeartbeatAck,
    HeartbeatMissed,
    RealtimeConnectionChanged(ConnectionState),
    HostStatusLoaded(Result<HostStatusResponse, String>),
    HostModeChanged(HostMode),
    HostResumeResult(Result<HostResumeResponse, String>),
    AbortOutcome {
        card_key: String,
        outcome: AfAbortOutcome,
    },
    RetryPinnedAbort(String),
    RetryRemoteAttach,
    QaRequestsLoaded(Result<Vec<QaRequest>, String>),
    QaActionResult(Result<(), String>),
    QaResultUpdated {
        project_id: Option<String>,
        af_run: String,
    },
    OpenTaskQa(String),
    StateUpdated(Box<DeskState>),
    StateError(String),
    RealtimeResynced,
    SelectSession(String),
    SelectProject(String),
    NavigateHome,
    NavigateConfirm,
    NavigateSettings,
    NavigateConnections,
    OpenConnectWizard(Option<ExternalConnectorKind>),
    CloseConnectWizard,
    ConnectorsLoaded(Result<UnifiedConnectorsResponse, String>),
    ConnectorUpserted(Result<ExternalConnectorStatus, String>),
    ConnectorOAuthStarted(Result<OAuthStartResponse, String>),
    ConnectorActionDone(Result<String, String>),
    BotBindingsLoaded {
        bot_id: String,
        bindings: Vec<BotChannelBinding>,
    },
    BotApprovalCardsLoaded(Vec<BotApprovalCard>),
    OpenWebUi(Option<String>),
    ToggleTheme,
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
    InboxActionResult {
        item_id: String,
        result: Result<(), String>,
    },
    OptimisticRemoveInboxItem(String),
    OptimisticRemoveBotApproval(String),
    OpenNewSessionModal,
    OpenAddProjectModal,
    CloseAddProjectModal,
    AddProjectResult(Result<Option<String>, Box<ProjectAddFailure>>),
    DiscardProjectDraft(String),
    RequestStartFreshProjectPm {
        project_id: String,
        session_id: String,
    },
    ProjectPmReset(Result<(String, Option<String>), String>),
    RequestArchiveSession {
        project_id: String,
        session_id: String,
    },
    SessionArchived {
        project_id: String,
        session_id: String,
        result: Result<(), String>,
    },
    RequestRemoveProject(String),
    ProjectRemoved {
        project_id: String,
        result: Result<(), String>,
    },
    OpenAddBotModal,
    CloseAddBotModal,
    BotCreated(Result<Box<BotSummary>, String>),
    BotTemplatesLoaded(Result<BotTemplatesResponse, String>),
    BotImportPreviewReady(Result<Box<BotImportPreviewOutcome>, String>),
    BotImportCommitted(Result<String, String>),
    ToggleDiffPane,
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
    SessionFilesLoaded {
        session_id: String,
        generation: u64,
        result: Result<SessionFileListResponse, String>,
    },
    SessionFileContentLoaded {
        session_id: String,
        path: String,
        generation: u64,
        result: Result<SessionFileContentResponse, String>,
    },
    SessionGitStatusLoaded {
        session_id: String,
        generation: u64,
        result: Result<SessionGitStatusResponse, String>,
    },
    SelectBot(String),
    BotsLoaded {
        estop: bool,
        bots: Vec<BotSummary>,
    },
    BotScopeLoaded {
        bot_id: String,
        runs: Vec<BotRunSummary>,
        messages: Vec<BotChatMessage>,
        walkthrough: Option<WalkthroughGraph>,
        genui_blocks: Vec<GenUiBlock>,
        routines: Vec<BotRoutineSummary>,
        workflows: Vec<WorkflowDefinitionRecord>,
        workflow_runs: Vec<WorkflowRunRecord>,
        detail_loaded: bool,
        provider_preference: Option<BotProviderPreference>,
        provider_binding: Option<BotProviderBinding>,
    },
    BotModelPatchFailed {
        bot_id: String,
        message: String,
    },
    SessionModelPatchFailed {
        session_id: String,
        message: String,
    },
    OpenRoutineModal {
        bot_id: String,
        routine: Option<BotRoutineSummary>,
    },
    CloseRoutineModal,
    RoutineSaved(Result<String, String>),
    RoutineDryRunResult(Result<String, String>),
    OpenWorkflowModal {
        bot_id: String,
        workflow: Option<WorkflowDefinitionRecord>,
    },
    CloseWorkflowModal,
    WorkflowSaved(Result<String, String>),
    WorkflowDryRunResult(Result<WorkflowDryRunResponse, String>),
    WorkflowStepsLoaded(Result<WorkflowRunStepsResponse, String>),
    BotGenUiBlockChanged(String),
    BotChatDelta {
        bot_id: String,
        message_id: String,
        seq: u64,
        delta: String,
    },
    BotChatDone {
        bot_id: String,
        message_id: String,
        content: String,
    },
    BotChatChanged(String),
    BotBrowserCapabilities {
        bot_id: String,
        capabilities: Vec<BotCapability>,
    },
    BotBrowserStep(BotBrowserStepEvent),
    BotBrowserScreenshot {
        event: BotBrowserScreenshotEvent,
        png_bytes: Option<Vec<u8>>,
    },
    BotBrowserWall(BotBrowserWallEvent),
    BotsBusy(bool),
    BotsError(Option<String>),
    BotsActionResult(Result<(), String>),
    OpenMcpMarketplaceInstall {
        entry: Box<McpCatalogEntry>,
        existing: Option<Box<McpMarketplaceInstallView>>,
    },
    CloseMcpMarketplaceInstall,
    McpMarketplaceLoaded(
        Result<(McpMarketplaceCatalogResponse, Vec<McpMarketplaceInstallView>), String>,
    ),
    McpMarketplacePreviewLoaded(Result<Box<McpMarketplacePreviewResponse>, String>),
    McpMarketplacePreviewTestLoaded(Result<Box<McpServerTestResult>, String>),
    McpMarketplaceInstalled(Result<Box<McpMarketplaceInstallView>, String>),
    McpMarketplaceActionResult {
        message: Option<String>,
        installs: Result<Vec<McpMarketplaceInstallView>, String>,
    },
    ProviderAccountsLoaded(Result<ProviderAccountsListResponse, String>),
    UsageLimitsLoaded(Result<RateLimitsResponse, String>),
    UsageRefreshFinished,
    FactorySettingsLoaded(Result<FactorySettings, String>),
    ProviderFailoverToast(ProviderFailoverEvent),
    ProviderAccountCreated(Result<(), String>),
    ProviderAccountActionResult(Result<(), String>),
    AccountLoginCommandLoaded(Result<AccountLoginCommandResponse, String>),
    OpenAddAccountModal,
    CloseAddAccountModal,
    OpenSettingsFromToast,
    DismissFailoverToast,
    OpenAfWorkflowModal {
        project_id: String,
        select_id: Option<String>,
    },
    CloseAfWorkflowModal,
    AfCompositionsLoaded {
        project_id: String,
        result: Result<Box<AfCompositionListResponse>, String>,
    },
    AfCompositionChecked(Result<Box<AfCheckCompositionResponse>, String>),
    AfCompositionSaved {
        project_id: String,
        result: Result<Box<AfSaveCompositionOutcome>, String>,
    },
    AfCompositionDeleted {
        project_id: String,
        result: Result<String, String>,
    },
    OpenAfStartModal {
        project_id: String,
    },
    CloseAfStartModal,
    AfRunStarted(Result<AfStartRunOutcome, String>),
    AfKitInstalled {
        project_id: String,
        result: Result<(), String>,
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
    realtime_gen: Arc<AtomicU64>,
    managed_server_slot: Arc<Mutex<Option<ManagedDeskServer>>>,
    remote_tunnel_slot: Arc<Mutex<Option<ManagedSshTunnel>>>,
    active_bot_slot: Arc<Mutex<Option<String>>>,
}

fn map_import_preview_response(
    source_label: &str,
    result: Result<BotImportPreviewResponse, DeskError>,
) -> Result<Box<BotImportPreviewOutcome>, String> {
    let resp = result.map_err(|err| err.to_string())?;
    let Some(install_preview) = resp.install_preview else {
        return Err(resp
            .message_ko
            .unwrap_or_else(|| "가져오기 미리보기를 생성하지 못했습니다.".to_string()));
    };
    let meta = resp.result.as_ref();
    let title_ko = meta
        .map(|m| m.title_ko.clone())
        .or(resp.title_ko)
        .or_else(|| install_preview.pack.as_ref().map(|p| p.title.clone()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "가져온 봇".to_string());
    let summary_ko = meta
        .map(|m| m.summary_ko.clone())
        .or(resp.summary_ko)
        .or_else(|| install_preview.pack.as_ref().map(|p| p.summary.clone()))
        .unwrap_or_default();
    let policy_epoch = meta
        .map(|m| m.policy_epoch)
        .or(resp.policy_epoch)
        .unwrap_or(1);
    let mut blockers = resp.blockers;
    for msg in install_preview.blocker_messages() {
        if !blockers.contains(&msg) {
            blockers.push(msg);
        }
    }
    Ok(Box::new(BotImportPreviewOutcome {
        title_ko,
        summary_ko,
        source_label: source_label.to_string(),
        policy_epoch,
        blockers,
        install_preview,
        files: resp.files,
    }))
}

pub struct ConnectedDesk {
    pub client: DeskClient,
    pub auto_discovered: bool,
    pub state_file: Option<PathBuf>,
    pub managed_server: Option<ManagedDeskServer>,
    pub remote_tunnel: Option<ManagedSshTunnel>,
    pub connection_mode: ConnectionMode,
    pub initial_host_mode: Option<HostMode>,
}

pub enum ResolvedConnection {
    Connected(Box<ConnectedDesk>),
    DiscoveryFailed { error: String },
    RemoteAttachFailed { destination: String, error: String },
}

fn launch_options_from_args(args: &Args) -> ServerLaunchOptions {
    ServerLaunchOptions {
        home: args.home.clone(),
        server_entry: args.server_entry.clone(),
        node_bin: args.node_bin.clone(),
        autostart: !args.no_autostart,
    }
}

#[cfg(test)]
fn format_discovered_server_label(home_dir: &Path, managed_pid: Option<u32>) -> String {
    match managed_pid {
        Some(pid) => format!("standalone: {} (pid {pid})", home_dir.display()),
        None => format!("auto: {}", home_dir.display()),
    }
}

pub fn resolve_connection_sync(
    runtime: &Runtime,
    args: &Args,
    tunnel_exit_tx: Option<async_channel::Sender<BackendMsg>>,
) -> Result<ResolvedConnection> {
    if args.is_remote_mode() {
        let opts = RemoteAttachOptions::from_args(args)?;
        let destination = opts.destination.clone();
        return match runtime.block_on(connect_remote_desk(&opts, tunnel_exit_tx)) {
            Ok(attached) => Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
                client: attached.client,
                auto_discovered: false,
                state_file: None,
                managed_server: None,
                remote_tunnel: Some(attached.tunnel),
                connection_mode: ConnectionMode::Remote {
                    destination: attached.destination,
                    instance_id: attached.instance_id,
                    local_port: attached.local_port,
                },
                initial_host_mode: attached.host_mode,
            }))),
            Err(err) => Ok(ResolvedConnection::RemoteAttachFailed {
                destination,
                error: err.to_string(),
            }),
        };
    }

    let explicit_token = args.resolve_explicit_token()?;
    if let (Some(url), Some(token)) = (&args.url, &explicit_token) {
        let config = DeskConfig::new(url, token)?;
        let client = DeskClient::new(config)?;
        return Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
            client,
            auto_discovered: false,
            state_file: args.state_file.clone(),
            managed_server: None,
            remote_tunnel: None,
            connection_mode: ConnectionMode::Local {
                is_standalone: false,
            },
            initial_host_mode: None,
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
    let managed_pid = managed_server.as_ref().map(ManagedDeskServer::pid);
    Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
        client,
        auto_discovered: true,
        state_file,
        managed_server,
        remote_tunnel: None,
        connection_mode: ConnectionMode::Local {
            is_standalone: managed_pid.is_some(),
        },
        initial_host_mode: None,
    })))
}

impl BackendController {
    pub fn new(runtime: Arc<Runtime>, ui_tx: async_channel::Sender<BackendMsg>) -> Self {
        let (pty_cmd_tx, pty_cmd_rx) = mpsc::unbounded_channel();
        let client_slot = Arc::new(Mutex::new(None));
        let binding_store_slot = Arc::new(Mutex::new(None));
        let realtime_slot = Arc::new(Mutex::new(None));
        let realtime_gen = Arc::new(AtomicU64::new(0));
        let managed_server_slot = Arc::new(Mutex::new(None));
        let remote_tunnel_slot = Arc::new(Mutex::new(None));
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
            realtime_gen,
            managed_server_slot,
            remote_tunnel_slot,
            active_bot_slot,
        }
    }

    pub fn set_remote_tunnel(&self, tunnel: Option<ManagedSshTunnel>) {
        let prev = {
            let mut guard = self
                .remote_tunnel_slot
                .lock()
                .expect("remote tunnel slot");
            std::mem::replace(&mut *guard, tunnel)
        };
        if let Some(mut old) = prev {
            old.shutdown();
        }
    }

    pub fn shutdown_remote_tunnel(&self) {
        let tunnel = self
            .remote_tunnel_slot
            .lock()
            .expect("remote tunnel slot")
            .take();
        if let Some(mut t) = tunnel {
            t.shutdown();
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
        let rt_gen = self.realtime_gen.clone();
        let expected_gen = rt_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let tx = self.ui_tx.clone();

        self.runtime.spawn(async move {
            if let Some(prev) = old_rt {
                prev.shutdown().await;
            }
            start_realtime_on(client, rt_slot, rt_gen, expected_gen, tx).await;
        });
    }

    pub fn retry_discovery(&self, args: Args) {
        let tx = self.ui_tx.clone();
        let client_slot = self.client_slot.clone();
        let store_slot = self.binding_store_slot.clone();
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        let managed_slot = self.managed_server_slot.clone();
        let tunnel_slot = self.remote_tunnel_slot.clone();

        self.runtime.spawn(async move {
            if args.is_remote_mode() {
                let opts = match RemoteAttachOptions::from_args(&args) {
                    Ok(o) => o,
                    Err(err) => {
                        let _ = tx
                            .send(BackendMsg::RemoteAttachFailed {
                                destination: args.remote_ssh.clone().unwrap_or_default(),
                                reason: err.to_string(),
                            })
                            .await;
                        return;
                    }
                };
                let destination = opts.destination.clone();
                match connect_remote_desk(&opts, Some(tx.clone())).await {
                    Ok(attached) => {
                        let prev_tunnel = {
                            let mut guard = tunnel_slot.lock().expect("remote tunnel slot");
                            (*guard).replace(attached.tunnel)
                        };
                        if let Some(mut old) = prev_tunnel {
                            let _ = tokio::task::spawn_blocking(move || old.shutdown()).await;
                        }
                        *store_slot.lock().expect("binding store") = None;
                        *client_slot.lock().expect("client slot") = Some(attached.client.clone());
                        let old_rt = rt_slot.lock().expect("realtime slot").take();
                        if let Some(prev) = old_rt {
                            prev.shutdown().await;
                        }
                        let expected_gen = rt_gen.fetch_add(1, Ordering::AcqRel) + 1;
                        let _ = tx
                            .send(BackendMsg::ServerReady {
                                auto_discovered: false,
                                connection_mode: ConnectionMode::Remote {
                                    destination: attached.destination,
                                    instance_id: attached.instance_id,
                                    local_port: attached.local_port,
                                },
                                initial_host_mode: attached.host_mode,
                            })
                            .await;
                        start_realtime_on(attached.client, rt_slot, rt_gen, expected_gen, tx)
                            .await;
                    }
                    Err(err) => {
                        let _ = tx
                            .send(BackendMsg::RemoteAttachFailed {
                                destination,
                                reason: err.to_string(),
                            })
                            .await;
                    }
                }
                return;
            }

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
                            managed_server: None,
                            remote_tunnel: None,
                            connection_mode: ConnectionMode::Local {
                                is_standalone: false,
                            },
                            initial_host_mode: None,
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
                        managed_server,
                        remote_tunnel: _,
                        connection_mode,
                        initial_host_mode,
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
                    let expected_gen = rt_gen.fetch_add(1, Ordering::AcqRel) + 1;
                    let _ = tx
                        .send(BackendMsg::ServerReady {
                            auto_discovered,
                            connection_mode,
                            initial_host_mode,
                        })
                        .await;
                    start_realtime_on(client, rt_slot, rt_gen, expected_gen, tx).await;
                }
                Ok(ResolvedConnection::DiscoveryFailed { error }) => {
                    let _ = tx.send(BackendMsg::ServerDiscoveryFailed(error)).await;
                }
                Ok(ResolvedConnection::RemoteAttachFailed { destination, error }) => {
                    let _ = tx
                        .send(BackendMsg::RemoteAttachFailed {
                            destination,
                            reason: error,
                        })
                        .await;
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
            let res = map_diff_response(client.post_session_diff(&session_id, &scope).await, scope);
            let _ = tx
                .send(BackendMsg::DiffLoaded {
                    session_id,
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn load_session_files(&self, session_id: String, generation: u64) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_session_files(&session_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SessionFilesLoaded {
                    session_id,
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn read_session_file(&self, session_id: String, path: String, generation: u64) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .read_session_file(&session_id, &path)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SessionFileContentLoaded {
                    session_id,
                    path,
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn load_session_git_status(&self, session_id: String, generation: u64) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_session_git_status(&session_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SessionGitStatusLoaded {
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
        self.send_message_with_attachments(session_id, text, Vec::new());
    }

    pub fn send_message_with_attachments(
        &self,
        session_id: String,
        text: String,
        attachments: Vec<desk_protocol::MessageAttachment>,
    ) {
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
                .send_session_message_with_attachments(&session_id, &text, &attachments, WhenBusy::Queue)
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
        let item_id = item.id.clone();
        if item.is_af_managed() {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult {
                item_id,
                result: Err("자동 검증으로 관리되는 항목은 읽기 전용입니다.".to_string()),
            });
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult {
                item_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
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
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            let _ = tx
                .send(BackendMsg::InboxActionResult {
                    item_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn dismiss_inbox(&self, id: String) {
        if id.starts_with("af:") {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult {
                item_id: id,
                result: Err("자동 검증으로 관리되는 항목은 숨길 수 없습니다.".to_string()),
            });
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult {
                item_id: id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = client
                .dismiss_inbox_items(vec![id.clone()], None)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            let _ = tx
                .send(BackendMsg::InboxActionResult {
                    item_id: id,
                    result: res,
                })
                .await;
        });
    }

    pub fn add_project(&self, source: AddProjectSource) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AddProjectResult(Err(Box::new(
                ProjectAddFailure::plain("Desk 서버에 연결되지 않았습니다."),
            ))));
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let path = match source {
                AddProjectSource::LocalFolder(path) => path,
                AddProjectSource::GitClone(url) => match client.clone_project(&url).await {
                    Ok(cloned_path) => cloned_path,
                    Err(err) => {
                        let _ = tx
                            .send(BackendMsg::AddProjectResult(Err(Box::new(
                                ProjectAddFailure::from_desk_error(err, None),
                            ))))
                            .await;
                        return;
                    }
                },
                AddProjectSource::CleanupV1AndAdd(path) => {
                    if let Err(failure) = client.install_remove_v1_registrations(&path).await {
                        let _ = tx.send(BackendMsg::AddProjectResult(Err(failure))).await;
                        return;
                    }
                    path
                }
            };
            let result = match client.add_project_by_path_detailed(&path).await {
                Ok(project_id) => {
                    if let Some(ref pid) = project_id {
                        let _ = client.ensure_project_pm(pid).await;
                    }
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    Ok(project_id)
                }
                Err(failure) => Err(failure),
            };
            let _ = tx.send(BackendMsg::AddProjectResult(result)).await;
        });
    }

    pub fn ensure_orchestrator(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            if client.ensure_orchestrator().await.is_ok() {
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            }
        });
    }

    pub fn ensure_project_pm(&self, project_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            if client.ensure_project_pm(&project_id).await.is_ok() {
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            }
        });
    }

    pub fn start_fresh_project_pm(&self, project_id: String, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::ProjectPmReset(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = match client.start_fresh_project_pm(&project_id, &session_id).await {
                Ok(new_session_id) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    Ok((project_id, new_session_id))
                }
                Err(err) => Err(format_start_fresh_pm_error(&err)),
            };
            let _ = tx.send(BackendMsg::ProjectPmReset(result)).await;
        });
    }

    pub fn archive_session(&self, project_id: String, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionArchived {
                project_id,
                session_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = match client.archive_session(&session_id, false).await {
                Ok(_) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    Ok(())
                }
                Err(err) => Err(format_archive_session_error(&err)),
            };
            let _ = tx
                .send(BackendMsg::SessionArchived {
                    project_id,
                    session_id,
                    result,
                })
                .await;
        });
    }

    pub fn remove_project(&self, project_id: String, is_af_managed: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::ProjectRemoved {
                project_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = match execute_remove_project(&client, &project_id, is_af_managed).await {
                Ok(()) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    Ok(())
                }
                Err(msg) => Err(msg),
            };
            let _ = tx
                .send(BackendMsg::ProjectRemoved { project_id, result })
                .await;
        });
    }

    pub fn start_session(&self, submit: NewSessionSubmit) {
        self.start_session_with_attachments(submit, Vec::new());
    }

    pub fn start_session_with_attachments(
        &self,
        submit: NewSessionSubmit,
        attachments: Vec<desk_protocol::MessageAttachment>,
    ) {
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
                model: submit.model,
                effort: submit.effort,
                account_id: submit.account_id,
                purpose: None,
                title: None,
                text: Some(submit.text),
                attachments,
                create_worktree: Some(submit.create_worktree),
            };
            let res = client.start_session(&req).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::SessionStarted(res)).await;
        });
    }

    pub fn update_session_model(
        &self,
        session_id: String,
        model: Option<String>,
        effort: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let req = UpdateSessionRequest {
                model: Some(model),
                effort: Some(effort),
            };
            if let Err(err) = client.update_session(&session_id, &req).await {
                let _ = tx
                    .send(BackendMsg::SessionModelPatchFailed {
                        session_id,
                        message: err.to_string(),
                    })
                    .await;
                return;
            }
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
        });
    }

    pub fn update_role_provider_defaults(
        &self,
        role_key: &'static str,
        provider: String,
        model: Option<String>,
        effort: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let patch = serde_json::json!({
                "providers": {
                    role_key: {
                        "provider": provider,
                        "model": model,
                        "effort": effort,
                    }
                }
            });
            if let Err(err) = client.patch_settings(&patch).await {
                let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
                return;
            }
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
        });
    }

    pub fn refresh_provider_accounts(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_provider_accounts()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ProviderAccountsLoaded(res)).await;
        });
    }

    pub fn refresh_usage_limits(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_usage_limits().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::UsageLimitsLoaded(res)).await;
        });
    }

    pub fn refresh_all_provider_usage(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::UsageRefreshFinished);
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let accounts_res = client
                .probe_all_provider_accounts()
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountsLoaded(accounts_res))
                .await;
            let limits_res = client.get_usage_limits().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::UsageLimitsLoaded(limits_res)).await;
            let _ = tx.send(BackendMsg::UsageRefreshFinished).await;
        });
    }

    pub fn create_provider_account(&self, req: CreateProviderAccountRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::ProviderAccountCreated(Err(
                    "Desk 서버에 연결되지 않았습니다.".to_string(),
                )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client.create_provider_account(&req).await {
                Ok(_) => {
                    let list_res = client
                        .list_provider_accounts()
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BackendMsg::ProviderAccountsLoaded(list_res)).await;
                    let _ = tx.send(BackendMsg::ProviderAccountCreated(Ok(()))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ProviderAccountCreated(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn toggle_provider_account(&self, account_id: String, enabled: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let req = UpdateProviderAccountRequest {
                enabled: Some(enabled),
                ..Default::default()
            };
            let res = client
                .update_provider_account(&account_id, &req)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            if res.is_ok()
                && let Ok(list) = client.list_provider_accounts().await
            {
                let _ = tx.send(BackendMsg::ProviderAccountsLoaded(Ok(list))).await;
            }
            let _ = tx.send(BackendMsg::ProviderAccountActionResult(res)).await;
        });
    }

    pub fn reorder_provider_accounts(&self, account_ids: Vec<String>) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .reorder_provider_accounts(&account_ids)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            if res.is_ok()
                && let Ok(list) = client.list_provider_accounts().await
            {
                let _ = tx.send(BackendMsg::ProviderAccountsLoaded(Ok(list))).await;
            }
            let _ = tx.send(BackendMsg::ProviderAccountActionResult(res)).await;
        });
    }

    pub fn delete_provider_account(&self, account_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .delete_provider_account(&account_id)
                .await
                .map_err(|e| e.to_string());
            if res.is_ok()
                && let Ok(list) = client.list_provider_accounts().await
            {
                let _ = tx.send(BackendMsg::ProviderAccountsLoaded(Ok(list))).await;
            }
            let _ = tx.send(BackendMsg::ProviderAccountActionResult(res)).await;
        });
    }

    pub fn probe_provider_account(&self, account_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .probe_provider_account(&account_id)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            if res.is_ok()
                && let Ok(list) = client.list_provider_accounts().await
            {
                let _ = tx.send(BackendMsg::ProviderAccountsLoaded(Ok(list))).await;
            }
            let _ = tx.send(BackendMsg::ProviderAccountActionResult(res)).await;
        });
    }

    pub fn fetch_account_login_command(&self, account_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .account_login_command(&account_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::AccountLoginCommandLoaded(res)).await;
        });
    }

    pub fn patch_provider_settings(&self, patch: serde_json::Value) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .patch_settings(&patch)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ProviderAccountActionResult(res)).await;
        });
    }

    pub fn refresh_factory_settings(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_factory_settings()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::FactorySettingsLoaded(res)).await;
        });
    }

    pub fn update_factory_settings(&self, enabled: Option<bool>, lessons_auto_inject: Option<bool>) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::FactorySettingsLoaded(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .patch_factory_settings(enabled, lessons_auto_inject, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::FactorySettingsLoaded(res)).await;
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

    pub fn create_bot(&self, req: CreateBotRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotCreated(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        self.runtime.spawn(async move {
            match client.create_bot(&req).await {
                Ok(created) => {
                    *active_bot_slot.lock().expect("active bot slot") = Some(created.bot_id.clone());
                    let _ = fetch_and_emit_bots(&client, &active_bot_slot, &tx).await;
                    let _ = tx.send(BackendMsg::BotCreated(Ok(Box::new(created)))).await;
                }
                Err(err) => {
                    let _ = tx.send(BackendMsg::BotCreated(Err(err.to_string()))).await;
                }
            }
        });
    }

    pub fn load_bot_templates(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotTemplatesLoaded(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_bot_templates(None)
                .await
                .map_err(|err| err.to_string());
            let _ = tx.send(BackendMsg::BotTemplatesLoaded(res)).await;
        });
    }

    pub fn preview_bot_template(&self, template_id: String, pack_version: u32) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotImportPreviewReady(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .preview_bot_template(
                    &template_id,
                    &BotTemplatePreviewRequest {
                        pack_version,
                        bot_id: None,
                    },
                )
                .await
                .map(|resp| {
                    Box::new(BotImportPreviewOutcome {
                        title_ko: resp.listing.title_ko,
                        summary_ko: resp.listing.summary_ko,
                        source_label: "갤러리 팩".to_string(),
                        policy_epoch: resp.policy_epoch,
                        blockers: resp.preview.blocker_messages(),
                        install_preview: resp.preview,
                        files: resp.files,
                    })
                })
                .map_err(|err| err.to_string());
            let _ = tx.send(BackendMsg::BotImportPreviewReady(res)).await;
        });
    }

    pub fn preview_link_import(
        &self,
        url: String,
        expected_sha256: Option<String>,
        selected_agent_slug: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotImportPreviewReady(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let outcome = client
                .preview_link_import(&BotLinkPreviewRequest {
                    url,
                    expected_sha256,
                    selected_agent_slug,
                })
                .await;
            let mapped = map_import_preview_response("링크에서", outcome);
            let _ = tx.send(BackendMsg::BotImportPreviewReady(mapped)).await;
        });
    }

    pub fn preview_bundle_import(
        &self,
        raw_text: String,
        file_name: Option<String>,
        selected_agent_slug: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotImportPreviewReady(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let outcome = client
                .preview_bundle_import(&BotBundlePreviewRequest {
                    format: Some("auto".to_string()),
                    file_name,
                    raw_text: Some(raw_text),
                    zip_base64: None,
                    selected_agent_slug,
                    git_commit: None,
                })
                .await;
            let mapped = map_import_preview_response("붙여넣기", outcome);
            let _ = tx.send(BackendMsg::BotImportPreviewReady(mapped)).await;
        });
    }

    pub fn approve_and_commit_bot_import(
        &self,
        preview: InstallIntentPreview,
        files: Vec<ImportBundleFile>,
        policy_epoch: u64,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotImportCommitted(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        self.runtime.spawn(async move {
            match client
                .approve_and_commit_install(&preview, files, policy_epoch)
                .await
            {
                Ok(committed) => {
                    let bot_id = committed
                        .bot_id
                        .unwrap_or_else(|| preview.intent_id.clone());
                    *active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
                    let _ = fetch_and_emit_bots(&client, &active_bot_slot, &tx).await;
                    let _ = tx.send(BackendMsg::BotImportCommitted(Ok(bot_id))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotImportCommitted(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn load_bot_scope(&self, bot_id: String) {
        *self.active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
        self.refresh_bot_scope(bot_id);
    }

    pub fn refresh_bot_scope(&self, bot_id: String) {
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

    pub fn submit_bot_genui(&self, bot_id: String, block_id: String, values: serde_json::Value) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.submit_bot_genui(&bot_id, &block_id, values).await {
                Ok(_) => {
                    let scope_res = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    scope_res
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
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
            let client_msg_id = format!(
                "gpui-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let result = match client
                .send_bot_message(&bot_id, &prompt, Some(&client_msg_id))
                .await
            {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                Err(DeskError::HttpStatus { status: 404 | 405, .. }) => {
                    match client.create_bot_run(&bot_id, &prompt, None).await {
                        Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                        Err(err) => Err(err.to_string()),
                    }
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn update_bot_approval_mode(
        &self,
        bot_id: String,
        approval_mode: String,
        autonomy_level: u8,
    ) {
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
                approval_mode: Some(approval_mode),
                autonomy_level: Some(autonomy_level),
                ..Default::default()
            };
            let result = match client.patch_bot(&bot_id, &patch).await {
                Ok(_) => fetch_and_emit_bots(&client, &active_bot_slot, &tx).await,
                Err(DeskError::HttpStatus { status: 400, .. }) => {
                    let fallback = BotPatchRequest {
                        autonomy_level: Some(autonomy_level),
                        ..Default::default()
                    };
                    match client.patch_bot(&bot_id, &fallback).await {
                        Ok(_) => fetch_and_emit_bots(&client, &active_bot_slot, &tx).await,
                        Err(err) => Err(err.to_string()),
                    }
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn patch_bot_model(
        &self,
        bot_id: String,
        harness: Option<String>,
        model: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotModelPatchFailed {
                bot_id,
                message: "Not connected to Desk server".to_string(),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let patch = BotPatchRequest {
                agent_harness: Some(harness),
                model: Some(model),
                ..Default::default()
            };
            match client.patch_bot(&bot_id, &patch).await {
                Ok(_) => {
                    let result = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
                }
                Err(err) => {
                    let msg = err.to_string();
                    let _ = tx
                        .send(BackendMsg::BotModelPatchFailed {
                            bot_id,
                            message: msg.clone(),
                        })
                        .await;
                    let _ = tx.send(BackendMsg::BotsActionResult(Err(msg))).await;
                }
            }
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

    pub fn update_bot_avatar_seed(&self, bot_id: String, avatar_seed: String) {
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
                avatar_seed: Some(avatar_seed),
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
                Ok(_) => {
                    let _ = fetch_and_emit_connectors(&client, &tx).await;
                    fetch_and_emit_bots(&client, &active_bot_slot, &tx).await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn update_bot_browser_capabilities(
        &self,
        bot_id: String,
        read_enabled: bool,
        interact_enabled: bool,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let existing = client
                .get_bot_detail(&bot_id)
                .await
                .map(|d| d.capabilities)
                .unwrap_or_default();
            let mut next_caps: Vec<BotCapabilityInput> = existing
                .into_iter()
                .filter(|cap| {
                    cap.capability != "browser.read" && cap.capability != "browser.interact"
                })
                .map(|cap| BotCapabilityInput {
                    capability: cap.capability,
                    scope_json: if cap.scope_json.trim().is_empty() {
                        "{}".to_string()
                    } else {
                        cap.scope_json
                    },
                })
                .collect();
            if read_enabled {
                next_caps.push(BotCapabilityInput {
                    capability: "browser.read".to_string(),
                    scope_json: r#"{"enabled":true}"#.to_string(),
                });
                if interact_enabled {
                    next_caps.push(BotCapabilityInput {
                        capability: "browser.interact".to_string(),
                        scope_json: "{}".to_string(),
                    });
                }
            }
            let patch = BotPatchRequest {
                capabilities: Some(next_caps),
                ..Default::default()
            };
            let result = match client.patch_bot(&bot_id, &patch).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn resolve_bot_browser_wall(
        &self,
        bot_id: String,
        action: String,
        run_id: Option<String>,
    ) {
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
            let result = match client
                .resolve_bot_browser_wall(&bot_id, &action, run_id.as_deref())
                .await
            {
                Ok(_) => fetch_and_emit_bots(&client, &active_bot_slot, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn refresh_connectors(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let _ = fetch_and_emit_connectors(&client, &tx).await;
        });
    }

    pub fn upsert_and_test_connector(&self, req: UpsertConnectorRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::ConnectorUpserted(Err(
                "Not connected to Desk server".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client.upsert_unified_connector(&req).await {
                Ok(connector) => {
                    let _ = client.test_unified_connector(&connector.id).await;
                    let _ = fetch_and_emit_connectors(&client, &tx).await;
                    let _ = tx.send(BackendMsg::ConnectorUpserted(Ok(connector))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ConnectorUpserted(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn test_connector(&self, id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let msg = match client.test_unified_connector(&id).await {
                Ok(res) if res.ok => Ok(format!(
                    "연결 확인 성공{}",
                    res.account_label
                        .as_deref()
                        .map(|a| format!(": {a}"))
                        .unwrap_or_default()
                )),
                Ok(res) => Err(res
                    .error
                    .unwrap_or_else(|| "연결 확인에 실패했습니다.".to_string())),
                Err(err) => Err(err.to_string()),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn sync_connector(&self, id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let msg = match client.sync_connector(&id).await {
                Ok(v) => {
                    let count = v.get("fetchedCount").and_then(|c| c.as_u64()).unwrap_or(0);
                    Ok(format!("동기화 완료 · 새 항목 {count}건"))
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn delete_connector(&self, id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let msg = match client.delete_unified_connector(&id).await {
                Ok(()) => Ok("연결이 해제되었습니다.".to_string()),
                Err(err) => Err(err.to_string()),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn start_connector_oauth(&self, id: String, req: OAuthStartRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .start_connector_oauth(&id, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ConnectorOAuthStarted(res)).await;
        });
    }

    pub fn complete_connector_oauth(&self, id: String, req: OAuthCompleteRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .complete_connector_oauth(&id, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorUpserted(res)).await;
        });
    }

    pub fn upsert_bot_binding(
        &self,
        bot_id: String,
        connector_id: String,
        mode: BotChannelBindingMode,
        owner_only_chat: bool,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let body = UpsertBotBindingRequest {
                mode,
                owner_only_chat: Some(owner_only_chat),
                allowlist: None,
            };
            let res = client
                .upsert_bot_channel_binding(&bot_id, &connector_id, &body)
                .await
                .map_err(|e| e.to_string());
            if let Ok(bindings) = client.list_bot_channel_bindings(&bot_id).await {
                let _ = tx
                    .send(BackendMsg::BotBindingsLoaded { bot_id, bindings })
                    .await;
            }
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx
                .send(BackendMsg::BotsActionResult(res.map(|_| ())))
                .await;
        });
    }

    pub fn delete_bot_binding(&self, bot_id: String, connector_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .delete_bot_channel_binding(&bot_id, &connector_id)
                .await
                .map_err(|e| e.to_string());
            if let Ok(bindings) = client.list_bot_channel_bindings(&bot_id).await {
                let _ = tx
                    .send(BackendMsg::BotBindingsLoaded { bot_id, bindings })
                    .await;
            }
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn execute_outbound_send_approval(&self, card: BotApprovalCard) {
        self.decide_bot_approval_card(card, true);
    }

    pub fn decide_bot_approval_card(&self, card: BotApprovalCard, approve: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let is_needs_you =
                card.source == "needs_you_run" || card.approval_id.starts_with("needs_you:");
            let result = if is_needs_you {
                client
                    .answer_needs_you_card(&card, if approve { "continue" } else { "cancel" })
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            } else if approve {
                if let Some(preview) = card.send_preview.as_ref() {
                    let action_class = match card.descriptor.action_class.as_str() {
                        "send" | "write_external" => Some(card.descriptor.action_class.clone()),
                        _ => None,
                    };
                    let req = SendExecuteRequest {
                        approval_id: card.approval_id.clone(),
                        bot_id: card.bot_id.clone(),
                        run_id: card.run_id.clone(),
                        action_id: None,
                        action_class,
                        policy_epoch: card.policy_epoch,
                        preview: OutboundSendPreviewInput::from(preview),
                    };
                    match client
                        .decide_bot_approval(
                            &card.approval_id,
                            &card.payload_sha256,
                            card.policy_epoch,
                            "approve",
                            None,
                        )
                        .await
                    {
                        Ok(_) => client
                            .execute_connector_send(&preview.connector_id, &req)
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                        Err(err) => Err(err.to_string()),
                    }
                } else {
                    client
                        .execute_bot_approval(
                            &card.bot_id,
                            &card.approval_id,
                            Some(&card.payload_sha256),
                            Some(card.policy_epoch),
                        )
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            } else {
                client
                    .decide_bot_approval(
                        &card.approval_id,
                        &card.payload_sha256,
                        card.policy_epoch,
                        "deny",
                        Some("rejected_from_gpui"),
                    )
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            };
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            let _ = fetch_and_emit_bots(&client, &active_bot_slot, &tx).await;
            if let Ok(cards) = client.list_bot_approvals().await {
                let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
            }
            if !card.bot_id.is_empty() {
                let _ = fetch_and_emit_bot_scope(&client, &card.bot_id, &tx).await;
            }
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn create_bot_routine(&self, bot_id: String, req: CreateBotRoutineRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::RoutineSaved(Err("Desk 서버에 연결되지 않았습니다.".to_string())));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.create_bot_routine(&bot_id, &req).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    Ok(saved.routine_id)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::RoutineSaved(res)).await;
        });
    }

    pub fn patch_bot_routine(
        &self,
        bot_id: String,
        routine_id: String,
        patch: PatchBotRoutineRequest,
        from_modal: bool,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let err = "Desk 서버에 연결되지 않았습니다.".to_string();
            if from_modal {
                let _ = self.ui_tx.try_send(BackendMsg::RoutineSaved(Err(err)));
            } else {
                let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(err)));
            }
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.patch_bot_routine(&bot_id, &routine_id, &patch).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    Ok(saved.routine_id)
                }
                Err(err) => Err(err.to_string()),
            };
            if from_modal {
                let _ = tx.send(BackendMsg::RoutineSaved(res)).await;
            } else {
                let _ = tx
                    .send(BackendMsg::BotsActionResult(res.map(|_| ())))
                    .await;
            }
        });
    }

    pub fn delete_bot_routine(&self, bot_id: String, routine_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.delete_bot_routine(&bot_id, &routine_id).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn dry_run_bot_routine(&self, bot_id: String, routine_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::RoutineDryRunResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.dry_run_bot_routine(&bot_id, &routine_id).await {
                Ok(val) => {
                    let result_label = val
                        .get("dryRun")
                        .and_then(|d| d.get("result"))
                        .and_then(|r| r.as_str())
                        .unwrap_or("사전 점검 완료");
                    Ok(format!("{routine_id}: {result_label}"))
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::RoutineDryRunResult(res)).await;
        });
    }

    pub fn create_bot_workflow(&self, bot_id: String, req: CreateBotWorkflowRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::WorkflowSaved(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.create_bot_workflow(&bot_id, &req).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    Ok(saved.workflow_id)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::WorkflowSaved(res)).await;
        });
    }

    pub fn patch_bot_workflow(
        &self,
        bot_id: String,
        workflow_id: String,
        patch: PatchBotWorkflowRequest,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::WorkflowSaved(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.patch_bot_workflow(&bot_id, &workflow_id, &patch).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    Ok(saved.workflow_id)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::WorkflowSaved(res)).await;
        });
    }

    pub fn delete_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.delete_bot_workflow(&bot_id, &workflow_id).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, &tx).await,
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn dry_run_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::WorkflowDryRunResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .dry_run_bot_workflow(&bot_id, &workflow_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::WorkflowDryRunResult(res)).await;
        });
    }

    pub fn run_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotsActionResult(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.run_bot_workflow(&bot_id, &workflow_id).await {
                Ok(run) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, &tx).await;
                    if let Ok(trace) = client.get_workflow_run_steps(&run.workflow_run_id).await {
                        let _ = tx.send(BackendMsg::WorkflowStepsLoaded(Ok(trace))).await;
                    }
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn inspect_workflow_run(&self, run_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_workflow_run_steps(&run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::WorkflowStepsLoaded(res)).await;
        });
    }

    pub fn cancel_workflow_run(&self, bot_id: String, run_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.cancel_workflow_run(&run_id).await {
                Ok(_) => {
                    if let Ok(trace) = client.get_workflow_run_steps(&run_id).await {
                        let _ = tx.send(BackendMsg::WorkflowStepsLoaded(Ok(trace))).await;
                    }
                    fetch_and_emit_bot_scope(&client, &bot_id, &tx).await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn complete_workflow_handoff(
        &self,
        bot_id: String,
        run_id: String,
        handoff_id: String,
        approved: bool,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let payload = serde_json::json!({
                "decision": if approved { "approve" } else { "reject" },
                "approved": approved,
            });
            let res = match client
                .complete_workflow_handoff(&run_id, &handoff_id, payload)
                .await
            {
                Ok(_) => {
                    if let Ok(trace) = client.get_workflow_run_steps(&run_id).await {
                        let _ = tx.send(BackendMsg::WorkflowStepsLoaded(Ok(trace))).await;
                    }
                    fetch_and_emit_bot_scope(&client, &bot_id, &tx).await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn deny_bot_approval_card(&self, card: BotApprovalCard) {
        self.decide_bot_approval_card(card, false);
    }

    pub fn fetch_host_status(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_host_status().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::HostStatusLoaded(res)).await;
        });
    }

    pub fn resume_host(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::HostResumeResult(Err(
                "Desk 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.resume_host().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::HostResumeResult(res)).await;
        });
    }

    pub fn post_af_abort(&self, card_key: String, target: AbortTarget) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AbortOutcome {
                card_key,
                outcome: AfAbortOutcome::UnknownOutcome,
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let outcome = parse_af_abort_outcome(client.post_af_abort(&target).await);
            let _ = tx
                .send(BackendMsg::AbortOutcome { card_key, outcome })
                .await;
        });
    }

    pub fn list_af_compositions(&self, project_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionsLoaded {
                project_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_af_compositions(&project_id)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfCompositionsLoaded {
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn check_af_composition(&self, project_id: String, yaml: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionChecked(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .check_af_composition(&project_id, &yaml)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::AfCompositionChecked(res)).await;
        });
    }

    pub fn save_af_composition(&self, id: String, req: AfSaveCompositionRequest) {
        let project_id = req.project.clone();
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionSaved {
                project_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .save_af_composition(&id, &req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfCompositionSaved {
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn delete_af_composition(&self, project_id: String, id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionDeleted {
                project_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .delete_af_composition(&project_id, &id)
                .await
                .map(|r| r.id)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfCompositionDeleted {
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn start_af_run(&self, req: AfStartRunRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfRunStarted(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_af_run(&req).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::AfRunStarted(res)).await;
        });
    }

    pub fn install_project_kit(&self, project_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfKitInstalled {
                project_id,
                result: Err("Desk 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.install_project_kit(&project_id).await {
                Ok(op) if op.code == 0 && !op.timed_out => Ok(()),
                Ok(op) => Err(if !op.stderr.trim().is_empty() {
                    op.stderr.trim().to_string()
                } else {
                    format!("프로젝트 엔진 업데이트에 실패했습니다 (종료 코드 {}).", op.code)
                }),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx
                .send(BackendMsg::AfKitInstalled {
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn refresh_qa_requests(&self, project_id: Option<String>, af_run: Option<String>) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_qa_requests(project_id.as_deref(), af_run.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::QaRequestsLoaded(res)).await;
        });
    }

    pub fn refresh_mcp_marketplace(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.get_mcp_marketplace_catalog().await {
                Ok(catalog) => match client.list_mcp_marketplace_installs().await {
                    Ok(installs) => Ok((catalog, installs.installs)),
                    Err(err) => Err(err.to_string()),
                },
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::McpMarketplaceLoaded(res)).await;
        });
    }

    pub fn preview_mcp_marketplace(&self, req: McpMarketplacePreviewRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::McpMarketplacePreviewLoaded(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .preview_mcp_marketplace(&req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::McpMarketplacePreviewLoaded(res)).await;
        });
    }

    pub fn preview_test_mcp_marketplace(&self, req: McpMarketplacePreviewTestRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::McpMarketplacePreviewTestLoaded(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .preview_test_mcp_marketplace(&req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::McpMarketplacePreviewTestLoaded(res)).await;
        });
    }

    pub fn install_mcp_marketplace(&self, req: McpMarketplaceInstallRequest) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::McpMarketplaceInstalled(Err(
                "Desk 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .install_mcp_marketplace(&req)
                .await
                .map(|env| Box::new(env.install))
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::McpMarketplaceInstalled(res)).await;
        });
    }

    pub fn test_mcp_marketplace_install(&self, install_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let outcome = client.test_mcp_marketplace_install(&install_id).await;
            let message = match &outcome {
                Ok(resp) => match &resp.result {
                    McpServerTestResult::Ok { tool_count, .. } => {
                        Some(format!("연결 확인됨 ({tool_count}개 도구)"))
                    }
                    McpServerTestResult::Err { error, .. } => Some(format!("연결 오류: {error}")),
                },
                Err(err) => Some(format!("테스트 실패: {err}")),
            };
            let installs = client
                .list_mcp_marketplace_installs()
                .await
                .map(|r| r.installs)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::McpMarketplaceActionResult { message, installs })
                .await;
        });
    }

    pub fn toggle_mcp_marketplace_install(&self, install_id: String, enabled: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let req = McpMarketplaceToggleRequest {
                enabled: Some(enabled),
                target_providers: None,
                target_bot_ids: None,
                bot_id: None,
            };
            let action = client.toggle_mcp_marketplace_install(&install_id, &req).await;
            let message = match action {
                Ok(env) => Some(if env.install.enabled {
                    format!("{} 활성화됨", env.install.title_ko)
                } else {
                    format!("{} 비활성화됨", env.install.title_ko)
                }),
                Err(err) => Some(format!("상태 변경 실패: {err}")),
            };
            let installs = client
                .list_mcp_marketplace_installs()
                .await
                .map(|r| r.installs)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::McpMarketplaceActionResult { message, installs })
                .await;
        });
    }

    pub fn uninstall_mcp_marketplace(&self, install_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let message = match client.uninstall_mcp_marketplace(&install_id).await {
                Ok(()) => Some("MCP 서버를 제거했습니다.".to_string()),
                Err(err) => Some(format!("제거 실패: {err}")),
            };
            let installs = client
                .list_mcp_marketplace_installs()
                .await
                .map(|r| r.installs)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::McpMarketplaceActionResult { message, installs })
                .await;
        });
    }

    pub fn create_qa_request(
        &self,
        project_id: String,
        af_run: String,
        required_platforms: Vec<QaPlatform>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::QaActionResult(Err(
                "Desk 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let req_id = format!(
                "qa-gpui-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let body = CreateQaRequestBody {
                request_id: req_id,
                project_id: project_id.clone(),
                af_run: af_run.clone(),
                suite_id: "af-mobile-smoke".to_string(),
                required_platforms,
            };
            match client.create_qa_request(&body).await {
                Ok(_) => {
                    let list = client
                        .list_qa_requests(Some(&project_id), Some(&af_run))
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BackendMsg::QaRequestsLoaded(list)).await;
                    let _ = tx.send(BackendMsg::QaActionResult(Ok(()))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::QaActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn approve_qa_request(&self, request_id: String, expected_payload_sha256: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client
                .approve_qa_request(&request_id, &expected_payload_sha256)
                .await
            {
                Ok(updated) => {
                    let list = client
                        .list_qa_requests(Some(&updated.project_id), Some(&updated.af_run))
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BackendMsg::QaRequestsLoaded(list)).await;
                    let _ = tx.send(BackendMsg::QaActionResult(Ok(()))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::QaActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn cancel_qa_job(&self, request_id: String, platform: QaPlatform, attempt: u32) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client.cancel_qa_job(&request_id, platform, attempt).await {
                Ok(_) => {
                    if let Ok(req) = client.get_qa_request(&request_id).await {
                        let list = client
                            .list_qa_requests(Some(&req.project_id), Some(&req.af_run))
                            .await
                            .map_err(|e| e.to_string());
                        let _ = tx.send(BackendMsg::QaRequestsLoaded(list)).await;
                    }
                    let _ = tx.send(BackendMsg::QaActionResult(Ok(()))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::QaActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn rerun_qa_job(&self, request_id: String, platform: QaPlatform) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client.rerun_qa_job(&request_id, platform).await {
                Ok(_) => {
                    if let Ok(req) = client.get_qa_request(&request_id).await {
                        let list = client
                            .list_qa_requests(Some(&req.project_id), Some(&req.af_run))
                            .await
                            .map_err(|e| e.to_string());
                        let _ = tx.send(BackendMsg::QaRequestsLoaded(list)).await;
                    }
                    let _ = tx.send(BackendMsg::QaActionResult(Ok(()))).await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::QaActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn shutdown(&self) {
        self.realtime_gen.fetch_add(1, Ordering::AcqRel);
        let _ = self.pty_cmd_tx.send(PtyCommand::Shutdown);
        if let Some(handle) = self.realtime_slot.lock().expect("realtime slot").take() {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
        self.shutdown_remote_tunnel();
        self.shutdown_managed_server();
    }
}

impl Drop for BackendController {
    fn drop(&mut self) {
        self.shutdown_remote_tunnel();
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

    if let Ok(cards) = client.list_bot_approvals().await {
        let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
    }

    if let Some(bot_id) = target_bot_id {
        fetch_and_emit_bot_scope(client, &bot_id, tx).await?;
    }
    Ok(())
}

async fn fetch_and_emit_connectors(
    client: &DeskClient,
    tx: &async_channel::Sender<BackendMsg>,
) -> std::result::Result<(), String> {
    let res = client
        .list_unified_connectors()
        .await
        .map_err(|e| e.to_string());
    let _ = tx.send(BackendMsg::ConnectorsLoaded(res.clone())).await;
    res.map(|_| ())
}

async fn fetch_and_emit_bot_scope(
    client: &DeskClient,
    bot_id: &str,
    tx: &async_channel::Sender<BackendMsg>,
) -> std::result::Result<(), String> {
    let (
        runs_res,
        messages_res,
        walkthrough_res,
        genui_res,
        detail_res,
        workflows_res,
        wf_runs_res,
        bindings_res,
        approvals_res,
    ) = tokio::join!(
        client.list_bot_runs(bot_id),
        client.list_bot_messages(bot_id),
        client.get_bot_walkthrough(bot_id),
        client.list_bot_genui(bot_id),
        client.get_bot_detail(bot_id),
        client.list_bot_workflows(bot_id),
        client.list_workflow_runs(),
        client.list_bot_channel_bindings(bot_id),
        client.list_bot_approvals(),
    );
    let runs = runs_res.map_err(|e| e.to_string())?;
    let messages = messages_res.unwrap_or_default();
    let walkthrough = walkthrough_res.ok();
    let genui_blocks = genui_res.unwrap_or_default();
    let detail_loaded = detail_res.is_ok();
    let (routines, provider_preference, provider_binding) = if let Ok(detail) = detail_res {
        let _ = tx
            .send(BackendMsg::BotBrowserCapabilities {
                bot_id: bot_id.to_string(),
                capabilities: detail.capabilities,
            })
            .await;
        (detail.routines, detail.provider_preference, detail.provider_binding)
    } else {
        (Vec::new(), None, None)
    };
    let workflows = workflows_res.unwrap_or_default();
    let workflow_runs = wf_runs_res
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.bot_id == bot_id)
        .collect();
    let bindings = bindings_res.unwrap_or_default();
    let _ = tx
        .send(BackendMsg::BotScopeLoaded {
            bot_id: bot_id.to_string(),
            runs,
            messages,
            walkthrough,
            genui_blocks,
            routines,
            workflows,
            workflow_runs,
            detail_loaded,
            provider_preference,
            provider_binding,
        })
        .await;
    let _ = tx
        .send(BackendMsg::BotBindingsLoaded {
            bot_id: bot_id.to_string(),
            bindings,
        })
        .await;
    if let Ok(cards) = approvals_res {
        let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SnapshotRetryPolicy {
    max_attempts: usize,
    base_delay: Duration,
    max_delay: Duration,
}

impl Default for SnapshotRetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(4),
        }
    }
}

fn is_transient_snapshot_error(err: &DeskError) -> bool {
    match err {
        DeskError::Transport(_) => true,
        DeskError::HttpStatus { status, .. } => {
            *status == 408 || *status == 429 || (500..=599).contains(status)
        }
        DeskError::InvalidConfig(_)
        | DeskError::Decode(_)
        | DeskError::Protocol(_)
        | DeskError::PtyAttachFailed { .. }
        | DeskError::SessionRevoked
        | DeskError::InstanceMismatch { .. }
        | DeskError::Io(_) => false,
    }
}

fn snapshot_jitter_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    nanos ^ (u64::from(std::process::id()) << 32)
}

fn jittered_snapshot_backoff(attempt: usize, policy: SnapshotRetryPolicy, seed: u64) -> Duration {
    let shift = u32::try_from(attempt.min(16)).unwrap_or(16);
    let base_ms = u64::try_from(policy.base_delay.as_millis()).unwrap_or(u64::MAX);
    let max_ms = u64::try_from(policy.max_delay.as_millis()).unwrap_or(u64::MAX);
    let exp_ms = base_ms.saturating_mul(1u64 << shift).min(max_ms);
    if exp_ms == 0 {
        return Duration::ZERO;
    }

    let mut x = seed ^ (attempt as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;

    let half = (exp_ms / 2).max(1);
    let span = exp_ms.saturating_sub(half);
    let jittered = half.saturating_add(if span > 0 { x % (span + 1) } else { 0 });
    Duration::from_millis(jittered.min(max_ms))
}

fn format_start_fresh_pm_error(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("turn_running") {
                return "진행 중인 답변이 끝난 뒤 대화를 비울 수 있습니다.".to_string();
            }
            if lower.contains("request_open") {
                return "열려 있는 확인 요청을 먼저 처리해 주세요.".to_string();
            }
            format!("대화를 비우지 못했습니다 (HTTP {status}).")
        }
        _ => "대화를 비우지 못했습니다.".to_string(),
    }
}

fn format_archive_session_error(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("af_run_not_ended") {
                return "진행 중인 작업은 삭제할 수 없습니다. 먼저 작업을 중단하거나 완료해 주세요."
                    .to_string();
            }
            if lower.contains("not_archivable") {
                return "이 대화는 삭제할 수 없습니다.".to_string();
            }
            format!("대화를 삭제하지 못했습니다 (HTTP {status}).")
        }
        _ => "대화를 삭제하지 못했습니다.".to_string(),
    }
}

fn format_project_delete_error(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("project_busy") || lower.contains("active run") {
                return "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요."
                    .to_string();
            }
            format!("프로젝트를 삭제하지 못했습니다 (HTTP {status}).")
        }
        DeskError::InvalidConfig(_) => "올바른 프로젝트 ID가 아닙니다.".to_string(),
        _ => "프로젝트를 삭제하지 못했습니다.".to_string(),
    }
}

async fn execute_remove_project(
    client: &DeskClient,
    project_id: &str,
    is_af_managed: bool,
) -> Result<(), String> {
    if is_af_managed {
        match client.remove_af_project(project_id).await {
            Ok(op) => match classify_project_remove_op(&op) {
                AfProjectRemoveOutcome::Removed => Ok(()),
                AfProjectRemoveOutcome::Busy(msg) => Err(msg),
                AfProjectRemoveOutcome::NotRegistered => client
                    .delete_project(project_id)
                    .await
                    .map_err(|err| format_project_delete_error(&err)),
                AfProjectRemoveOutcome::Failed(msg) => Err(msg),
            },
            Err(DeskError::HttpStatus {
                status: 404 | 405 | 501 | 503,
                ..
            }) => client
                .delete_project(project_id)
                .await
                .map_err(|err| format_project_delete_error(&err)),
            Err(err) => Err(format_project_delete_error(&err)),
        }
    } else {
        match client.delete_project(project_id).await {
            Ok(()) => Ok(()),
            Err(DeskError::HttpStatus {
                status: 409,
                ref message,
            }) if message.to_ascii_lowercase().contains("af_project_managed") => {
                match client.remove_af_project(project_id).await {
                    Ok(op) => match classify_project_remove_op(&op) {
                        AfProjectRemoveOutcome::Removed => Ok(()),
                        AfProjectRemoveOutcome::Busy(msg)
                        | AfProjectRemoveOutcome::Failed(msg) => Err(msg),
                        AfProjectRemoveOutcome::NotRegistered => {
                            Err("프로젝트를 찾을 수 없습니다.".to_string())
                        }
                    },
                    Err(err) => Err(format_project_delete_error(&err)),
                }
            }
            Err(err) => Err(format_project_delete_error(&err)),
        }
    }
}

async fn refresh_snapshot_and_emit(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
) {
    let Ok(snap) = client.get_snapshot().await else {
        return;
    };
    let base_state = rt_slot
        .lock()
        .expect("realtime slot")
        .as_ref()
        .map(|h| h.state().borrow().clone());
    let mut next_state = base_state.unwrap_or_else(|| DeskState {
        snapshot: None,
        inbox: Vec::new(),
        last_seq: 0,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    });
    next_state.last_seq = next_state.last_seq.max(snap.seq);
    next_state.inbox = snap.inbox.clone();
    next_state.snapshot = Some(snap);
    let _ = tx
        .send(BackendMsg::StateUpdated(Box::new(next_state)))
        .await;
}

async fn start_realtime_on(
    client: DeskClient,
    rt_slot: Arc<Mutex<Option<RealtimeHandle>>>,
    rt_gen: Arc<AtomicU64>,
    expected_gen: u64,
    tx: async_channel::Sender<BackendMsg>,
) {
    start_realtime_with_policy(
        client,
        rt_slot,
        rt_gen,
        expected_gen,
        tx,
        SnapshotRetryPolicy::default(),
    )
    .await;
}

async fn start_realtime_with_policy(
    client: DeskClient,
    rt_slot: Arc<Mutex<Option<RealtimeHandle>>>,
    rt_gen: Arc<AtomicU64>,
    expected_gen: u64,
    tx: async_channel::Sender<BackendMsg>,
    policy: SnapshotRetryPolicy,
) {
    let max_attempts = policy.max_attempts.max(1);
    for attempt in 0..max_attempts {
        if rt_gen.load(Ordering::Acquire) != expected_gen || tx.is_closed() {
            return;
        }
        match RealtimeClient::new(client.clone()).start().await {
            Ok(handle) => {
                if rt_gen.load(Ordering::Acquire) != expected_gen || tx.is_closed() {
                    handle.shutdown().await;
                    return;
                }
                let mut state_rx = handle.state();
                let mut notice_rx = handle.subscribe_notices();
                {
                    let initial = state_rx.borrow().clone();
                    let _ = tx.send(BackendMsg::StateUpdated(Box::new(initial))).await;
                }
                *rt_slot.lock().expect("realtime slot") = Some(handle);
                let tx_notices = tx.clone();
                let client_notices = client.clone();
                tokio::spawn(async move {
                    loop {
                        match notice_rx.recv().await {
                            Ok(RealtimeNotice::SessionTranscriptChanged { session_id }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::SessionTranscriptChanged(session_id))
                                    .await;
                            }
                            Ok(RealtimeNotice::BotGenUiBlock { bot_id, .. }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::BotGenUiBlockChanged(bot_id))
                                    .await;
                            }
                            Ok(RealtimeNotice::BotBrowserStep(ev)) => {
                                let _ = tx_notices.send(BackendMsg::BotBrowserStep(ev)).await;
                            }
                            Ok(RealtimeNotice::BotBrowserScreenshot(ev)) => {
                                let tx_shot = tx_notices.clone();
                                let client_shot = client_notices.clone();
                                tokio::spawn(async move {
                                    let png_bytes = client_shot
                                        .get_bot_browser_screenshot(&ev.bot_id, &ev.artifact_id)
                                        .await
                                        .ok();
                                    let _ = tx_shot
                                        .send(BackendMsg::BotBrowserScreenshot {
                                            event: ev,
                                            png_bytes,
                                        })
                                        .await;
                                });
                            }
                            Ok(RealtimeNotice::BotBrowserWall(ev)) => {
                                let _ = tx_notices.send(BackendMsg::BotBrowserWall(ev)).await;
                            }
                            Ok(RealtimeNotice::BotChatDelta {
                                bot_id,
                                message_id,
                                seq,
                                delta,
                                ..
                            }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::BotChatDelta {
                                        bot_id,
                                        message_id,
                                        seq,
                                        delta,
                                    })
                                    .await;
                            }
                            Ok(RealtimeNotice::BotChatDone {
                                bot_id,
                                message_id,
                                content,
                                ..
                            }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::BotChatDone {
                                        bot_id,
                                        message_id,
                                        content,
                                    })
                                    .await;
                            }
                            Ok(RealtimeNotice::BotChatUpdated { bot_id, .. }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::BotChatChanged(bot_id))
                                    .await;
                            }
                            Ok(RealtimeNotice::Resynced { .. }) => {
                                let _ = tx_notices.send(BackendMsg::RealtimeResynced).await;
                            }
                            Ok(RealtimeNotice::HeartbeatAck) => {
                                let _ = tx_notices.send(BackendMsg::HeartbeatAck).await;
                            }
                            Ok(RealtimeNotice::HeartbeatMissed) => {
                                let _ = tx_notices.send(BackendMsg::HeartbeatMissed).await;
                            }
                            Ok(RealtimeNotice::HostModeChanged { mode, .. }) => {
                                let _ = tx_notices.send(BackendMsg::HostModeChanged(mode)).await;
                            }
                            Ok(RealtimeNotice::ProviderFailover(event)) => {
                                let _ = tx_notices
                                    .send(BackendMsg::ProviderFailoverToast(event))
                                    .await;
                            }
                            Ok(RealtimeNotice::QaResult {
                                project_id, af_run, ..
                            }) => {
                                let _ = tx_notices
                                    .send(BackendMsg::QaResultUpdated { project_id, af_run })
                                    .await;
                            }
                            Ok(RealtimeNotice::ConnectionChanged(conn_state)) => {
                                let _ = tx_notices
                                    .send(BackendMsg::RealtimeConnectionChanged(conn_state))
                                    .await;
                            }
                            Ok(_) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                let _ = tx_notices.send(BackendMsg::RealtimeResynced).await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                });
                while state_rx.changed().await.is_ok() {
                    if rt_gen.load(Ordering::Acquire) != expected_gen {
                        break;
                    }
                    let next = state_rx.borrow().clone();
                    if tx
                        .send(BackendMsg::StateUpdated(Box::new(next)))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                return;
            }
            Err(err) => {
                let has_more = attempt + 1 < max_attempts;
                if has_more && is_transient_snapshot_error(&err) {
                    let delay =
                        jittered_snapshot_backoff(attempt, policy, snapshot_jitter_seed());
                    tokio::time::sleep(delay).await;
                    continue;
                }
                if rt_gen.load(Ordering::Acquire) == expected_gen && !tx.is_closed() {
                    let _ = tx.send(BackendMsg::StateError(err.to_string())).await;
                }
                return;
            }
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

const SYSTEM_PROMPT_TAGS: [&str; 5] = [
    "codeden_status",
    "codeden_updates",
    "agentflow_status",
    "agentflow_updates",
    "system-reminder",
];

const MAX_INLINE_SUMMARY_CHARS: usize = 160;

pub fn map_diff_response(
    response: std::result::Result<DiffResult, DeskError>,
    scope: DiffScope,
) -> std::result::Result<DiffResult, String> {
    match response {
        Ok(diff) => Ok(diff),
        Err(err) if is_no_checkpoints_error(&err) => Ok(DiffResult {
            scope,
            files: Vec::new(),
            turns: Vec::new(),
            against: None,
        }),
        Err(err) => Err(err.to_string()),
    }
}

fn is_no_checkpoints_error(err: &DeskError) -> bool {
    match err {
        DeskError::HttpStatus {
            status: 409,
            message,
        } => {
            let lower = message.to_ascii_lowercase();
            lower.contains("no_checkpoints") || lower.contains("no checkpoints yet")
        }
        _ => false,
    }
}

pub fn sanitize_user_prompt(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut cursor = 0;

    while cursor < normalized.len() {
        let Some(rel_lt) = normalized[cursor..].find('<') else {
            out.push_str(&normalized[cursor..]);
            break;
        };
        let lt_pos = cursor + rel_lt;
        if let Some(skip_end) = match_system_tag_block(&normalized, lt_pos) {
            out.push_str(&normalized[cursor..lt_pos]);
            cursor = skip_end;
        } else {
            out.push_str(&normalized[cursor..=lt_pos]);
            cursor = lt_pos + 1;
        }
    }

    collapse_excess_blank_lines(&out)
}

fn match_system_tag_block(src: &str, lt_pos: usize) -> Option<usize> {
    let after_lt = &src[lt_pos + 1..];
    let (is_closing, name_slice, name_offset) = if let Some(rest) = after_lt.strip_prefix('/') {
        (true, rest, lt_pos + 2)
    } else {
        (false, after_lt, lt_pos + 1)
    };

    let matched_tag = SYSTEM_PROMPT_TAGS.iter().copied().find(|tag| {
        if name_slice.len() < tag.len() {
            return false;
        }
        let Some(prefix) = name_slice.get(..tag.len()) else {
            return false;
        };
        if !prefix.eq_ignore_ascii_case(tag) {
            return false;
        }
        match name_slice.as_bytes().get(tag.len()) {
            None => true,
            Some(b) => *b == b'>' || *b == b'/' || b.is_ascii_whitespace(),
        }
    })?;

    let after_name = name_offset + matched_tag.len();
    let Some(open_gt) = find_tag_close(src, after_name) else {
        return Some(src.len());
    };

    if is_closing {
        return Some(open_gt + 1);
    }

    let before_gt = src[after_name..open_gt].trim_end();
    if before_gt.ends_with('/') {
        return Some(open_gt + 1);
    }

    match find_closing_tag_end(src, open_gt + 1, matched_tag) {
        Some(end) => Some(end),
        None => Some(src.len()),
    }
}

fn find_tag_close(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn find_closing_tag_end(src: &str, start: usize, tag: &str) -> Option<usize> {
    let mut pos = start;
    while pos < src.len() {
        let rel = src[pos..].find("</")?;
        let close_start = pos + rel;
        let after_slash = &src[close_start + 2..];
        if after_slash.len() >= tag.len()
            && let Some(prefix) = after_slash.get(..tag.len())
            && prefix.eq_ignore_ascii_case(tag)
        {
            let tail = &after_slash[tag.len()..];
            let trimmed = tail.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if trimmed.starts_with('>') {
                let ws_len = tail.len() - trimmed.len();
                return Some(close_start + 2 + tag.len() + ws_len + 1);
            }
        }
        pos = close_start + 2;
    }
    None
}

fn collapse_excess_blank_lines(raw: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let mut blank_run = 0usize;
    for line in raw.lines() {
        if line.trim().is_empty() {
            if !lines.is_empty() && blank_run == 0 {
                lines.push("");
                blank_run = 1;
            }
        } else {
            lines.push(line.trim_end());
            blank_run = 0;
        }
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n").trim().to_string()
}

fn format_iso_hhmm(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let time_part = trimmed
        .split_once('T')
        .or_else(|| trimmed.split_once(' '))
        .map(|(_, t)| t)
        .unwrap_or(trimmed);
    let candidate = time_part.get(..5)?;
    let bytes = candidate.as_bytes();
    if bytes.len() == 5
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
    {
        let hour: u8 = candidate[0..2].parse().ok()?;
        let min: u8 = candidate[3..5].parse().ok()?;
        if hour <= 23 && min <= 59 {
            return Some(candidate.to_string());
        }
    }
    None
}

#[derive(Default)]
struct PendingHookBatch {
    first_id: String,
    count: usize,
    events: Vec<String>,
    total_ms: u64,
    has_ms: bool,
    any_running: bool,
}

impl PendingHookBatch {
    fn push(&mut self, id: &str, value: &serde_json::Value) {
        if self.count == 0 {
            self.first_id = id.to_string();
        }
        self.count += 1;
        if let Some(event) = value
            .get("event")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && !self.events.iter().any(|e| e == event)
        {
            self.events.push(event.to_string());
        }
        if let Some(ms) = value
            .get("durationMs")
            .or_else(|| value.get("duration_ms"))
            .and_then(serde_json::Value::as_u64)
        {
            self.total_ms = self.total_ms.saturating_add(ms);
            self.has_ms = true;
        }
        let outcome = value
            .get("outcome")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let status = value
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if outcome == "running" || status == "in_progress" {
            self.any_running = true;
        }
    }

    fn flush(&mut self, out: &mut Vec<ThreadItemView>) {
        if self.count == 0 {
            return;
        }
        let status_word = if self.any_running {
            "진행 중"
        } else {
            "완료"
        };
        let mut body = format!("훅 실행 {}건 {status_word}", self.count);
        if !self.events.is_empty() {
            body.push_str(" · ");
            body.push_str(&self.events.join(", "));
        }
        let meta = if self.has_ms {
            Some(format!("{}ms", self.total_ms))
        } else {
            None
        };
        out.push(ThreadItemView {
            id: format!("hooks-{}", self.first_id),
            badge: "훅 실행".to_string(),
            role_kind: ThreadRoleKind::HookSummary,
            body,
            meta,
        });
        *self = Self::default();
    }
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

    let total_turns = snap.turns.len();
    for (ix, turn) in snap.turns.iter().enumerate() {
        let mut turn_views = Vec::new();
        let turn_ended = !matches!(turn.status, TurnStatus::Running);
        if let Some(records) = items_by_turn.remove(turn.id.as_str()) {
            collect_item_views(&records, turn_ended, &mut turn_views);
        }
        if turn_views.is_empty() {
            continue;
        }
        let turn_time = format_iso_hhmm(&turn.started_at);
        let status_suffix = match turn.status {
            TurnStatus::Failed => Some("실패"),
            TurnStatus::Interrupted => Some("종료됨"),
            _ => None,
        };
        let meta = match (turn_time, status_suffix) {
            (Some(t), Some(s)) => Some(format!("{t} · {s}")),
            (Some(t), None) => Some(t),
            (None, Some(s)) => Some(s.to_string()),
            (None, None) => None,
        };
        if total_turns > 1 || meta.is_some() {
            out.push(ThreadItemView {
                id: format!("turn-header-{}", ix + 1),
                badge: format!("Turn {}", ix + 1),
                role_kind: ThreadRoleKind::TurnHeader,
                body: String::new(),
                meta,
            });
        }
        out.extend(turn_views);
    }

    let mut remaining: Vec<&desk_protocol::ItemRecord> =
        items_by_turn.into_values().flatten().collect();
    remaining.sort_by_key(|r| r.position);
    collect_item_views(&remaining, false, &mut out);
    out
}

fn collect_item_views(
    records: &[&desk_protocol::ItemRecord],
    turn_ended: bool,
    out: &mut Vec<ThreadItemView>,
) {
    let mut pending_hooks = PendingHookBatch::default();

    for rec in records {
        if let Item::Other(v) = &rec.item {
            let kind = rec.item.kind_name();
            if kind.eq_ignore_ascii_case("followups") {
                continue;
            }
            if kind.eq_ignore_ascii_case("hook_run") {
                let outcome = v
                    .get("outcome")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if outcome == "failed" || outcome == "blocked" {
                    pending_hooks.flush(out);
                    out.push(format_failed_hook_item(rec, v, outcome));
                } else {
                    let id = rec.item.id().unwrap_or("hook");
                    pending_hooks.push(id, v);
                }
                continue;
            }
        }

        if let Some(view) = item_to_view(rec, turn_ended) {
            pending_hooks.flush(out);
            out.push(view);
        }
    }

    pending_hooks.flush(out);
}

fn format_failed_hook_item(
    rec: &desk_protocol::ItemRecord,
    v: &serde_json::Value,
    outcome: &str,
) -> ThreadItemView {
    let id = rec.item.id().unwrap_or("hook").to_string();
    let badge = if outcome == "blocked" {
        "훅 차단"
    } else {
        "훅 실패"
    };
    let label = v
        .get("label")
        .or_else(|| v.get("event"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("훅");
    let output_line = v
        .get("output")
        .and_then(serde_json::Value::as_str)
        .and_then(first_meaningful_line);
    let body = match output_line {
        Some(line) => format!(
            "{label} — {}",
            truncate_inline(&line, MAX_INLINE_SUMMARY_CHARS)
        ),
        None => label.to_string(),
    };
    let meta = v
        .get("durationMs")
        .or_else(|| v.get("duration_ms"))
        .and_then(serde_json::Value::as_u64)
        .map(|ms| format!("{ms}ms"));
    ThreadItemView {
        id,
        badge: badge.to_string(),
        role_kind: ThreadRoleKind::Error,
        body,
        meta,
    }
}

fn item_to_view(rec: &desk_protocol::ItemRecord, turn_ended: bool) -> Option<ThreadItemView> {
    let id = rec.item.id().unwrap_or("item").to_string();

    match &rec.item {
        Item::UserMessage(u) => {
            let text_body = sanitize_user_prompt(&u.input.text);
            let attach_labels: Vec<String> = u
                .input
                .attachments
                .iter()
                .map(|att| {
                    let name = att
                        .get("name")
                        .and_then(|v| v.as_str())
                        .or_else(|| att.get("path").and_then(|v| v.as_str()))
                        .unwrap_or("첨부 파일");
                    format!("📎 {name}")
                })
                .collect();
            let body = match (text_body.is_empty(), attach_labels.is_empty()) {
                (true, true) => return None,
                (false, true) => text_body,
                (true, false) => attach_labels.join(" · "),
                (false, false) => format!("{text_body}\n{}", attach_labels.join(" · ")),
            };
            Some(ThreadItemView {
                id,
                badge: "나".to_string(),
                role_kind: ThreadRoleKind::User,
                body,
                meta: format_iso_hhmm(&rec.created_at),
            })
        }
        Item::AssistantMessage(a) => {
            let cleaned = desk_protocol::bot_guard::scrub_legacy_brand(a.text.trim());
            let trimmed = cleaned.trim();
            if a.status != ItemStatus::InProgress && trimmed.is_empty() {
                return None;
            }
            let meta = if a.status == ItemStatus::InProgress {
                Some("작성 중…".to_string())
            } else {
                format_iso_hhmm(&rec.created_at)
            };
            Some(ThreadItemView {
                id,
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: trimmed.to_string(),
                meta,
            })
        }
        Item::Reasoning(r) => {
            let text = r
                .summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| r.text.trim());
            if text.is_empty() {
                return None;
            }
            Some(ThreadItemView {
                id,
                badge: "생각".to_string(),
                role_kind: ThreadRoleKind::Other,
                body: text.to_string(),
                meta: None,
            })
        }
        Item::ToolCall(t) => Some(format_tool_call_item(id, t)),
        Item::Plan(p) => {
            let trimmed = p.text.trim();
            if trimmed.is_empty() {
                return None;
            }
            Some(ThreadItemView {
                id,
                badge: "계획".to_string(),
                role_kind: ThreadRoleKind::Other,
                body: trimmed.to_string(),
                meta: None,
            })
        }
        Item::Error(e) => Some(ThreadItemView {
            id,
            badge: "오류".to_string(),
            role_kind: ThreadRoleKind::Error,
            body: e.error.message.trim().to_string(),
            meta: e.error.code.clone(),
        }),
        Item::Notice(n) => {
            let trimmed = n.message.trim();
            if trimmed.is_empty() {
                return None;
            }
            let badge = match n.level.trim().to_ascii_lowercase().as_str() {
                "warn" | "warning" => "주의",
                "error" => "알림 · 오류",
                _ => "알림",
            };
            Some(ThreadItemView {
                id,
                badge: badge.to_string(),
                role_kind: ThreadRoleKind::Other,
                body: trimmed.to_string(),
                meta: None,
            })
        }
        Item::Other(v) => format_other_item(id, rec.item.kind_name(), v, turn_ended),
    }
}

fn format_tool_call_item(id: String, t: &ToolCallItemFields) -> ThreadItemView {
    let tool_name = t.tool_name.trim();
    let badge = if tool_name.is_empty() {
        "도구".to_string()
    } else {
        tool_name.to_string()
    };

    let summary = t
        .title
        .as_deref()
        .and_then(clean_non_json_inline)
        .or_else(|| t.command.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.path.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.query.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.url.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.input.as_ref().and_then(summarize_json_value))
        .or_else(|| {
            t.output
                .as_ref()
                .and_then(|o| summarize_output_text(&o.text))
        })
        .unwrap_or_else(|| badge.clone());

    let meta = match t.status {
        ItemStatus::InProgress => Some("실행 중".to_string()),
        ItemStatus::Failed => match t.exit_code {
            Some(code) if code != 0 => Some(format!("실패 (exit {code})")),
            _ => Some("실패".to_string()),
        },
        ItemStatus::Declined | ItemStatus::Cancelled => Some("취소됨".to_string()),
        _ => t.duration_ms.map(|ms| format!("{ms}ms")),
    };

    ThreadItemView {
        id,
        badge,
        role_kind: ThreadRoleKind::Tool,
        body: truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS),
        meta,
    }
}

fn format_other_item(
    id: String,
    kind: &str,
    v: &serde_json::Value,
    turn_ended: bool,
) -> Option<ThreadItemView> {
    if kind.eq_ignore_ascii_case("tool_result") {
        let name = v
            .get("toolName")
            .or_else(|| v.get("tool_name"))
            .or_else(|| v.get("name"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("도구 결과");
        let summary = v
            .get("summary")
            .or_else(|| v.get("title"))
            .or_else(|| v.get("message"))
            .and_then(serde_json::Value::as_str)
            .and_then(clean_non_json_inline)
            .or_else(|| {
                v.get("output")
                    .and_then(|o| {
                        o.as_str()
                            .or_else(|| o.get("text").and_then(serde_json::Value::as_str))
                    })
                    .and_then(summarize_output_text)
            })
            .or_else(|| {
                v.get("content")
                    .or_else(|| v.get("text"))
                    .and_then(serde_json::Value::as_str)
                    .and_then(summarize_output_text)
            })
            .unwrap_or_else(|| "결과 수신 완료".to_string());
        let meta = v
            .get("durationMs")
            .or_else(|| v.get("duration_ms"))
            .and_then(serde_json::Value::as_u64)
            .map(|ms| format!("{ms}ms"));
        return Some(ThreadItemView {
            id,
            badge: name.to_string(),
            role_kind: ThreadRoleKind::Tool,
            body: truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS),
            meta,
        });
    }

    let readable = [
        "title",
        "message",
        "summary",
        "text",
        "question",
        "prompt",
        "description",
    ]
    .iter()
    .find_map(|key| {
        v.get(*key)
            .and_then(serde_json::Value::as_str)
            .and_then(clean_non_json_inline)
    })?;

    let badge = match kind.to_ascii_lowercase().as_str() {
        "approval_request" => classify_approval_request_badge(v, turn_ended),
        "user_question" => "질문",
        "todo_list" => "할 일",
        "subagent" => "하위 에이전트",
        _ => "기록",
    };

    Some(ThreadItemView {
        id,
        badge: badge.to_string(),
        role_kind: ThreadRoleKind::Other,
        body: truncate_inline(&readable, MAX_INLINE_SUMMARY_CHARS),
        meta: None,
    })
}

fn classify_approval_request_badge(v: &serde_json::Value, turn_ended: bool) -> &'static str {
    let status = v
        .get("status")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    let decision = v
        .get("decision")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    match decision.as_deref() {
        Some("allow_once" | "allow_session" | "allow_always" | "approve") => "승인됨",
        Some("deny" | "reject" | "abort") => "거절됨",
        _ => match status.as_deref() {
            Some("completed") => "승인됨",
            Some("declined") => "거절됨",
            Some("cancelled") => "취소됨",
            Some("failed") => "승인 종료",
            _ if turn_ended => "승인 종료",
            _ => "승인 요청",
        },
    }
}

fn clean_non_json_inline(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|val| summarize_json_value(&val));
    }
    first_meaningful_line(trimmed)
}

fn summarize_output_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|val| summarize_json_value(&val))
            .or_else(|| Some("결과 수신 완료".to_string()));
    }
    first_meaningful_line(trimmed)
}

fn summarize_json_value(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => first_meaningful_line(s),
        serde_json::Value::Object(map) => {
            for key in [
                "command",
                "cmd",
                "path",
                "file_path",
                "filePath",
                "pattern",
                "query",
                "url",
                "title",
                "summary",
                "message",
                "description",
                "prompt",
                "status",
            ] {
                if let Some(text) = map
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .and_then(first_meaningful_line)
                {
                    return Some(text);
                }
            }
            None
        }
        serde_json::Value::Array(items) if !items.is_empty() => {
            Some(format!("항목 {}건", items.len()))
        }
        _ => None,
    }
}

fn looks_like_json_blob(trimmed: &str) -> bool {
    (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
}

fn first_meaningful_line(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

fn truncate_inline(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{
        ItemRecord, Session, SessionStatus, TextItemFields, ToolKind, ToolOutput,
        TranscriptUserInput, Turn, UserMessageFields,
    };

    fn sample_session() -> Session {
        Session {
            id: "sess-1".to_string(),
            project_id: Some("proj-1".to_string()),
            role: "orchestrator".to_string(),
            session_mode: None,
            parent_session_id: None,
            purpose: "test".to_string(),
            work_key: None,
            scope: None,
            title: Some("Test Session".to_string()),
            provider: "claude".to_string(),
            model: None,
            effort: None,
            autonomy: None,
            status: SessionStatus::Idle,
            cwd: "/tmp/repo".to_string(),
            worktree_path: None,
            branch: None,
            base_branch: None,
            runner_id: None,
            root_thread_id: None,
            archived_at: None,
            af_run: None,
            created_at: "2026-11-26T20:00:00Z".to_string(),
            updated_at: "2026-11-26T20:00:00Z".to_string(),
            ended_at: None,
        }
    }

    fn make_record(turn_id: &str, position: u64, item: Item) -> ItemRecord {
        ItemRecord {
            session_id: "sess-1".to_string(),
            thread_id: "thread-1".to_string(),
            turn_id: turn_id.to_string(),
            position,
            item,
            created_at: "2026-11-26T20:44:00Z".to_string(),
            updated_at: "2026-11-26T20:44:00Z".to_string(),
        }
    }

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

    #[test]
    fn sanitize_user_prompt_strips_status_and_reminder_blocks() {
        let raw = r#"<codeden_status project="agentflow" at="2026-11-26T20:44:00Z">
Running: none
Idle: 2
</codeden_status>

<codeden_updates>
- Bot finished
</codeden_updates>

결제 웹훅 재시도 정리해 줘.
<system-reminder>Internal rule: do not leak.</system-reminder>

지수 백오프로 바꾸고 최대 5회로 맞춰 줘.
<agentflow_status mode="assisted">ok</agentflow_status>"#;

        let cleaned = sanitize_user_prompt(raw);
        assert_eq!(
            cleaned,
            "결제 웹훅 재시도 정리해 줘.\n\n지수 백오프로 바꾸고 최대 5회로 맞춰 줘."
        );
        assert!(!cleaned.contains("codeden_status"));
        assert!(!cleaned.contains("agentflow_status"));
        assert!(!cleaned.contains("system-reminder"));
    }

    #[test]
    fn sanitize_user_prompt_handles_unclosed_and_preserves_normal_text() {
        let truncated_trailing =
            "/code-review main\n\n<codeden_status scope=\"all projects\">\nRunning: none";
        assert_eq!(
            sanitize_user_prompt(truncated_trailing),
            "/code-review main"
        );

        let only_unclosed = "<agentflow_status project=\"demo\">truncated without closing";
        assert_eq!(sanitize_user_prompt(only_unclosed), "");

        let normal_with_angles = "Compare x < y and keep <div> in Korean 한글 테스트";
        assert_eq!(sanitize_user_prompt(normal_with_angles), normal_with_angles);
    }

    #[test]
    fn build_thread_items_collapses_hooks_and_omits_turn_uuids() {
        let turn_uuid = "68f773c7-1a2b-4c3d-9e8f-1234567890ab";
        let hook_1 = serde_json::json!({
            "id": "hook-14eb6d8f",
            "status": "completed",
            "kind": "hook_run",
            "event": "SessionStart",
            "outcome": "succeeded",
            "durationMs": 30
        });
        let hook_2 = serde_json::json!({
            "id": "hook-22ab9c10",
            "status": "completed",
            "kind": "hook_run",
            "event": "UserPromptSubmit",
            "outcome": "succeeded",
            "durationMs": 54
        });
        let hook_3 = serde_json::json!({
            "id": "hook-33cd1e22",
            "status": "completed",
            "kind": "hook_run",
            "event": "UserPromptSubmit",
            "outcome": "succeeded",
            "durationMs": 10
        });

        let snap = SessionSnapshot {
            seq: 1,
            session: sample_session(),
            threads: Vec::new(),
            turns: vec![Turn {
                id: turn_uuid.to_string(),
                thread_id: "thread-1".to_string(),
                session_id: "sess-1".to_string(),
                status: TurnStatus::Completed,
                started_at: "2026-11-26T20:44:12.000Z".to_string(),
                row_id: Some(1),
                completed_at: Some("2026-11-26T20:44:18.000Z".to_string()),
                error: None,
                fork_point: None,
                kind: None,
            }],
            items: vec![
                make_record(turn_uuid, 1, Item::Other(hook_1)),
                make_record(turn_uuid, 2, Item::Other(hook_2)),
                make_record(turn_uuid, 3, Item::Other(hook_3)),
                make_record(
                    turn_uuid,
                    4,
                    Item::UserMessage(UserMessageFields {
                        id: "u-1".to_string(),
                        status: ItemStatus::Completed,
                        input: TranscriptUserInput {
                            text: "<codeden_status>meta</codeden_status>\n\n안녕 봇!".to_string(),
                            attachments: Vec::new(),
                            from: None,
                        },
                    }),
                ),
                make_record(
                    turn_uuid,
                    5,
                    Item::ToolCall(Box::new(ToolCallItemFields {
                        id: "t-1".to_string(),
                        status: ItemStatus::Completed,
                        tool_name: "Bash".to_string(),
                        tool_kind: ToolKind::Command,
                        title: None,
                        input: Some(serde_json::json!({"command": "cargo test"})),
                        output: Some(ToolOutput {
                            text: "{\"ok\":true,\"summary\":\"all passed\"}".to_string(),
                            truncated: false,
                            total_bytes: None,
                            artifact_id: None,
                        }),
                        error: None,
                        duration_ms: Some(42),
                        command: Some("cargo test".to_string()),
                        cwd: None,
                        exit_code: Some(0),
                        path: None,
                        query: None,
                        url: None,
                        server: None,
                        tool: None,
                        action: None,
                        changes: None,
                    })),
                ),
                make_record(
                    turn_uuid,
                    6,
                    Item::AssistantMessage(TextItemFields {
                        id: "a-1".to_string(),
                        status: ItemStatus::Completed,
                        text: "테스트 통과했습니다.".to_string(),
                    }),
                ),
            ],
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        let items = build_thread_items(&snap);
        for item in &items {
            assert!(!item.id.contains(turn_uuid), "turn uuid leaked into id");
            assert!(!item.body.contains(turn_uuid), "turn uuid leaked into body");
            assert!(
                !item.body.contains("\"kind\":\"hook_run\""),
                "raw hook JSON leaked: {}",
                item.body
            );
            assert!(
                !item.body.contains("codeden_status"),
                "status xml leaked: {}",
                item.body
            );
        }

        let turn_header = items
            .iter()
            .find(|i| i.role_kind == ThreadRoleKind::TurnHeader)
            .expect("turn header");
        assert_eq!(turn_header.badge, "Turn 1");
        assert_eq!(turn_header.body, "");
        assert_eq!(turn_header.meta.as_deref(), Some("20:44"));

        let hook_summaries: Vec<_> = items
            .iter()
            .filter(|i| i.role_kind == ThreadRoleKind::HookSummary)
            .collect();
        assert_eq!(hook_summaries.len(), 1);
        assert_eq!(
            hook_summaries[0].body,
            "훅 실행 3건 완료 · SessionStart, UserPromptSubmit"
        );
        assert_eq!(hook_summaries[0].meta.as_deref(), Some("94ms"));

        let user = items
            .iter()
            .find(|i| i.role_kind == ThreadRoleKind::User)
            .expect("user message");
        assert_eq!(user.body, "안녕 봇!");

        let tool = items
            .iter()
            .find(|i| i.role_kind == ThreadRoleKind::Tool)
            .expect("tool call");
        assert_eq!(tool.badge, "Bash");
        assert_eq!(tool.body, "cargo test");
        assert_eq!(tool.meta.as_deref(), Some("42ms"));
    }

    #[test]
    fn maps_409_no_checkpoints_to_empty_diff_and_preserves_real_errors() {
        let empty = map_diff_response(
            Err(DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"no_checkpoints","message":"This session has no checkpoints yet"}}"#.to_string(),
            }),
            DiffScope::Session,
        )
        .expect("409 no_checkpoints should map to empty DiffResult");
        assert_eq!(empty.scope, DiffScope::Session);
        assert!(empty.files.is_empty());
        assert!(empty.turns.is_empty());
        assert!(empty.against.is_none());

        let empty_phrase = map_diff_response(
            Err(DeskError::HttpStatus {
                status: 409,
                message: "This session has no checkpoints yet".to_string(),
            }),
            DiffScope::Uncommitted,
        )
        .expect("409 no checkpoints yet should map to empty DiffResult");
        assert_eq!(empty_phrase.scope, DiffScope::Uncommitted);
        assert!(empty_phrase.files.is_empty());

        let not_a_repo = map_diff_response(
            Err(DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"not_a_repo","message":"Not a git repository"}}"#
                    .to_string(),
            }),
            DiffScope::Session,
        );
        assert!(not_a_repo.is_err());

        let server_err = map_diff_response(
            Err(DeskError::HttpStatus {
                status: 500,
                message: "internal error".to_string(),
            }),
            DiffScope::Session,
        );
        assert!(server_err.is_err());
    }

    #[test]
    fn transient_snapshot_error_classification_and_jittered_backoff_are_bounded() {
        assert!(is_transient_snapshot_error(&DeskError::Transport(
            "connection refused".to_string()
        )));
        assert!(is_transient_snapshot_error(&DeskError::HttpStatus {
            status: 503,
            message: "service unavailable".to_string(),
        }));
        assert!(is_transient_snapshot_error(&DeskError::HttpStatus {
            status: 429,
            message: "rate limited".to_string(),
        }));
        assert!(!is_transient_snapshot_error(&DeskError::HttpStatus {
            status: 401,
            message: "unauthorized".to_string(),
        }));
        assert!(!is_transient_snapshot_error(&DeskError::InvalidConfig(
            "bad url".to_string()
        )));

        let policy = SnapshotRetryPolicy {
            max_attempts: 5,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(600),
        };
        let mut observed = std::collections::HashSet::new();
        for attempt in 0..8 {
            let exp_cap = Duration::from_millis((100u64 << attempt.min(16)).min(600));
            let min_bound = exp_cap / 2;
            for seed in [1u64, 42, 999_999] {
                let d = jittered_snapshot_backoff(attempt, policy, seed);
                assert!(d >= min_bound, "attempt {attempt}: {d:?} < {min_bound:?}");
                assert!(d <= policy.max_delay, "attempt {attempt}: {d:?} > max");
                assert!(d <= exp_cap, "attempt {attempt}: {d:?} > {exp_cap:?}");
                if attempt == 2 {
                    observed.insert(d);
                }
            }
        }
        assert!(observed.len() > 1, "jitter should vary across seeds");
    }

    async fn spawn_snapshot_retry_mock(
        responses: Vec<u16>,
    ) -> (String, Arc<AtomicU64>, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = Arc::new(AtomicU64::new(0));
        let calls_ref = calls.clone();

        let handle = tokio::spawn(async move {
            let snap_body = serde_json::json!({
                "seq": 7,
                "serverVersion": "0.7.8",
                "generatedAt": "2026-11-26T22:00:00.000Z",
                "projects": [],
                "sessions": [],
                "inbox": [],
                "runner": { "connected": false, "state": "offline" }
            })
            .to_string();

            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let idx = calls_ref.fetch_add(1, Ordering::SeqCst) as usize;
                let status = responses.get(idx).copied().unwrap_or(503);
                let body = snap_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = socket.read(&mut buf).await;
                    let req = String::from_utf8_lossy(&buf);
                    if req.starts_with("GET /ws ") {
                        let _ = socket
                            .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    let err_body = r#"{"error":"err"}"#;
                    let resp = if status == 200 {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        format!(
                            "HTTP/1.1 {status} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            err_body.len(),
                            err_body
                        )
                    };
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://127.0.0.1:{port}"), calls, handle)
    }

    #[tokio::test]
    async fn start_realtime_retries_transient_snapshot_failures_and_succeeds() {
        let (url, calls, task) = spawn_snapshot_retry_mock(vec![503, 502, 200]).await;
        let client = DeskClient::new(DeskConfig::new(&url, "t".repeat(32)).unwrap()).unwrap();
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded();
        let policy = SnapshotRetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(20),
        };

        let rt_slot_run = rt_slot.clone();
        let rt_gen_run = rt_gen.clone();
        let runner = tokio::spawn(async move {
            start_realtime_with_policy(client, rt_slot_run, rt_gen_run, 1, tx, policy).await;
        });

        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("expected initial StateUpdated")
            .expect("channel open");
        assert!(matches!(first, BackendMsg::StateUpdated(state) if state.last_seq == 7));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(rt_slot.lock().unwrap().is_some());

        let handle = rt_slot.lock().unwrap().take();
        if let Some(handle) = handle {
            handle.shutdown().await;
        }
        rt_gen.fetch_add(1, Ordering::AcqRel);
        let _ = runner.await;
        task.abort();
    }

    #[tokio::test]
    async fn start_realtime_stops_immediately_on_401_and_bounds_exhausted_retries() {
        let (url_401, calls_401, task_401) = spawn_snapshot_retry_mock(vec![401, 200]).await;
        let client_401 =
            DeskClient::new(DeskConfig::new(&url_401, "t".repeat(32)).unwrap()).unwrap();
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded();
        let policy = SnapshotRetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(20),
        };

        start_realtime_with_policy(client_401, rt_slot.clone(), rt_gen.clone(), 1, tx, policy).await;
        let msg = rx.recv().await.expect("StateError on 401");
        assert!(matches!(msg, BackendMsg::StateError(_)));
        assert_eq!(calls_401.load(Ordering::SeqCst), 1);
        task_401.abort();

        let (url_503, calls_503, task_503) = spawn_snapshot_retry_mock(vec![503, 503, 503]).await;
        let client_503 =
            DeskClient::new(DeskConfig::new(&url_503, "t".repeat(32)).unwrap()).unwrap();
        let (tx2, rx2) = async_channel::unbounded();
        let policy3 = SnapshotRetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(15),
        };
        start_realtime_with_policy(client_503, rt_slot.clone(), rt_gen.clone(), 1, tx2, policy3)
            .await;
        let err_msg = rx2.recv().await.expect("StateError after exhausted retries");
        assert!(matches!(err_msg, BackendMsg::StateError(_)));
        assert_eq!(calls_503.load(Ordering::SeqCst), 3);
        task_503.abort();

        // Superseded generation exits without emitting StateError.
        let (url_sup, calls_sup, task_sup) = spawn_snapshot_retry_mock(vec![503, 200]).await;
        let client_sup =
            DeskClient::new(DeskConfig::new(&url_sup, "t".repeat(32)).unwrap()).unwrap();
        let (tx3, rx3) = async_channel::unbounded();
        rt_gen.store(2, Ordering::SeqCst);
        start_realtime_with_policy(client_sup, rt_slot, rt_gen, 1, tx3, policy3).await;
        assert_eq!(calls_sup.load(Ordering::SeqCst), 0);
        assert!(rx3.try_recv().is_err());
        task_sup.abort();
    }

    #[test]
    fn approval_request_badges_reflect_completion_decision_and_ended_turn() {
        let pending_val = serde_json::json!({
            "id": "apr-1",
            "kind": "approval_request",
            "status": "in_progress",
            "title": "Run `ls -la ~/.claude/skills`",
            "requestId": "req-1",
            "action": "exec"
        });
        assert_eq!(classify_approval_request_badge(&pending_val, false), "승인 요청");
        assert_eq!(classify_approval_request_badge(&pending_val, true), "승인 종료");

        let approved_val = serde_json::json!({
            "kind": "approval_request",
            "status": "completed",
            "decision": "allow_once",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(classify_approval_request_badge(&approved_val, true), "승인됨");

        let denied_val = serde_json::json!({
            "kind": "approval_request",
            "status": "declined",
            "decision": "deny",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(classify_approval_request_badge(&denied_val, false), "거절됨");

        let cancelled_val = serde_json::json!({
            "kind": "approval_request",
            "status": "cancelled",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(classify_approval_request_badge(&cancelled_val, true), "취소됨");
    }

    #[test]
    fn formats_session_archive_errors_in_plain_korean_without_jargon() {
        let running_err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"af_run_not_ended","message":"Cannot archive af session"}}"#
                .to_string(),
        };
        let running_msg = format_archive_session_error(&running_err);
        assert!(running_msg.contains("진행 중인 작업"));
        assert!(!running_msg.contains("af_"));
        assert!(!running_msg.contains("af "));

        let non_archivable = DeskError::HttpStatus {
            status: 400,
            message: r#"{"error":{"code":"not_archivable"}}"#.to_string(),
        };
        assert_eq!(
            format_archive_session_error(&non_archivable),
            "이 대화는 삭제할 수 없습니다."
        );

        let revoked = format_archive_session_error(&DeskError::SessionRevoked);
        assert!(revoked.contains("세션이 만료"));

        let turn_running = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"turn_running"}}"#.to_string(),
        };
        assert_eq!(
            format_start_fresh_pm_error(&turn_running),
            "진행 중인 답변이 끝난 뒤 대화를 비울 수 있습니다."
        );
        let request_open = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"request_open"}}"#.to_string(),
        };
        assert_eq!(
            format_start_fresh_pm_error(&request_open),
            "열려 있는 확인 요청을 먼저 처리해 주세요."
        );
    }

    #[tokio::test]
    async fn execute_remove_project_uses_sanctioned_af_verb_and_clean_fallback() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                (
                    "POST /api/af/project-remove HTTP/1.1",
                    200u16,
                    serde_json::json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": false })
                        .to_string(),
                ),
                (
                    "POST /api/af/project-remove HTTP/1.1",
                    200u16,
                    serde_json::json!({ "code": 2, "stdout": "", "stderr": "af: project_busy", "timedOut": false })
                        .to_string(),
                ),
                (
                    "POST /api/af/project-remove HTTP/1.1",
                    200u16,
                    serde_json::json!({ "code": 2, "stdout": "", "stderr": "af: unknown project", "timedOut": false })
                        .to_string(),
                ),
                (
                    "DELETE /api/projects/proj-fallback HTTP/1.1",
                    200u16,
                    serde_json::json!({ "ok": true }).to_string(),
                ),
                (
                    "DELETE /api/projects/proj-legacy HTTP/1.1",
                    200u16,
                    serde_json::json!({ "ok": true }).to_string(),
                ),
            ];
            for (expected_head, status, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.starts_with(expected_head),
                    "expected {expected_head}, got: {req}"
                );
                let http_resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let client = DeskClient::new(
            DeskConfig::new(format!("http://{addr}"), "test-token").unwrap(),
        )
        .unwrap();

        execute_remove_project(&client, "proj-af", true)
            .await
            .expect("af project remove succeeds");

        let busy_err = execute_remove_project(&client, "proj-busy", true)
            .await
            .expect_err("busy af project refuses without legacy fallback");
        assert!(busy_err.contains("진행 중인 작업"));
        assert!(!busy_err.contains("af:"));

        execute_remove_project(&client, "proj-fallback", true)
            .await
            .expect("not-registered af project falls back cleanly to DELETE");

        execute_remove_project(&client, "proj-legacy", false)
            .await
            .expect("legacy project uses DELETE directly");

        server.await.unwrap();
    }
}
