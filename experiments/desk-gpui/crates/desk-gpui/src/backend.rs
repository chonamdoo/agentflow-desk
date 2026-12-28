#[path = "chat_transport.rs"]
mod chat_transport;
#[path = "inbox_recheck.rs"]
mod inbox_recheck;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use chrono::{DateTime, Datelike, Local, NaiveDate, Timelike};
use desk_protocol::bots::BotSubagentConfig;
use desk_protocol::realtime::{BotChatProgress, ProviderLimitReachedNotice};
use desk_protocol::{
    AbortTarget, AccountLoginCommandResponse, ActiveComputerSessionDto, AdvanceRoomRequest,
    AfAbortOutcome, AfAttachRetryRequest, AfCheckCompositionResponse, AfCompositionListResponse,
    AfProjectRemoveOutcome, AfSaveCompositionOutcome, AfSaveCompositionRequest, AfStartRunOutcome,
    AfStartRunRequest, AfState, AgentConfigSyncCliResponse, ApprovalDecider, ApprovalDecision,
    AutomationItemRecord, BotApprovalCard, BotBrowserScreenshotEvent, BotBrowserStepEvent,
    BotBrowserWallEvent, BotBundlePreviewRequest, BotCapability, BotCapabilityInput,
    BotChannelBinding, BotChannelBindingMode, BotChatMessage, BotCreateOptionsResponse,
    BotImportPreviewResponse, BotIntegrationRecord, BotLinkPreviewRequest, BotMessagesPage,
    BotPatchRequest, BotProviderBinding, BotProviderPreference, BotRoutineSummary, BotRunSummary,
    BotSkillItem, BotSummary, BotTemplatePreviewRequest, BotTemplatesResponse, BotToneFile,
    CommitRoomCardRequest, ComputerStatusDto, ConnectionState, CreateBotRequest,
    CreateBotRoutineRequest, CreateBotWorkflowRequest, CreateProviderAccountRequest,
    CreateQaRequestBody, CreateRoomRequest, DeskClient, DeskConfig, DeskError, DeskState,
    DiffResult, DiffScope, DiscoveredDesk, ExternalConnectorKind, ExternalConnectorStatus,
    FactorySettings, GenUiBlock, GitHubConnectionResponse, HostMode, HostResumeResponse,
    HostStatusResponse, ImageEnginesResponse, ImageTestResponse, ImportBotSkillZipRequest,
    ImportBundleFile, InstallIntentPreview, Item, ItemStatus, KillSwitchResponse, McpCatalogEntry,
    McpCustomInstallRequest, McpCustomPreviewTestRequest, McpMarketplaceCatalogResponse,
    McpMarketplaceInstallRequest, McpMarketplaceInstallView, McpMarketplacePreviewRequest,
    McpMarketplacePreviewResponse, McpMarketplacePreviewTestRequest, McpMarketplaceToggleRequest,
    McpOAuthSaveTokenRequest, McpPreviewServer, McpServerTestResult, MobilePairResponse,
    MobileScope, NetworkPutRequest, NetworkSettingsResponse, NetworkStatus, OAuthCompleteRequest,
    OAuthStartRequest, OAuthStartResponse, OutboundSendPreviewInput, PatchBotRoutineRequest,
    PatchBotWorkflowRequest, ProjectAddFailure, ProjectPatchResult, ProjectRemoveBlocker,
    ProjectSettingsPatch, ProviderAccountsListResponse, ProviderFailoverEvent, QaNodesResponse,
    QaPlatform, QaRequest, QueuedMessageRecord, RateLimitsResponse, RealtimeClient, RealtimeHandle,
    RealtimeNotice, RefreshProviderModelsResponse, RestoreFilesRequest, RestoreFilesResponse,
    ResumableSessionEntry, ResumeRecoveryResponse, RoomCardCommitResult, RoomDetail, RoomMemberRef,
    RoomMessage, RoomMessagesPage, RoomProgressEvent, RoomSummary, RuntimeResponse,
    ScheduleCalendarResponse, SecretsListResponse, SelfImprovementProjectState,
    SelfImprovementProposalExport, SelfImprovementSettings, SendExecuteRequest,
    ServerTranscriptSearchQuery, ServerTranscriptSearchResponse, SessionSnapshot, SessionStatus,
    SessionToolApprovalRecord, SessionTranscriptExport, SessionWorkItem,
    SessionWorkItemHistoryEntry, SetNetworkPasswordRequest, SetNetworkPasswordResponse,
    SettingsDocument, SetupCompleteResponse, SetupLoginCommandResponse, SetupStatusResponse,
    SlashCommand, StartSessionOutcome, StartSessionRequest, StartSideChatRequest,
    TailscalePairRequest, TailscalePairResponse, TailscaleStatus, TailscaleVpnProbe,
    ToolCallItemFields, ToolOutputBlobResponse, TurnStatus, UnifiedConnectorsResponse,
    UpdateNotesResponse, UpdateProviderAccountRequest, UpdateRoomRequest, UpdateSessionRequest,
    UpdateStatusResponse, UploadBotToneRequest, UpsertBotBindingRequest, UpsertConnectorRequest,
    UsageBreakdownRequest, UsageBreakdownResponse, UsageBudgetsResponse, UsageLimitsResponse,
    UsageProjectSummary, UsageReportQuery, UsageReportResponse, UsageSessionSummary,
    UsageSettingsResponse, VoiceInventoryResponse, WorkflowDefinitionRecord,
    WorkflowDryRunResponse, WorkflowRunRecord, WorkflowRunStepsResponse, WorktreeCleanupOutcome,
    classify_project_remove_blocker, classify_project_remove_op, format_attach_retry_cleared,
    format_attach_retry_error, parse_af_abort_outcome, parse_project_remove_http_blocker,
    types::{SessionFileContentResponse, SessionFileListResponse, SessionGitStatusResponse},
};
use tokio::runtime::Runtime;
use tokio::sync::watch;

use crate::add_bot_modal::{
    PresetBotSpec, PresetRoomProvisionPlan, match_existing_bot_id, next_available_slug_from_strs,
};
use crate::bot_import_views::BotImportPreviewOutcome;
use crate::bot_subagent_save::{BotPatch, PatchedBot};
use crate::cli::Args;
use crate::completion_check;
use crate::features::workflows::af_workflow_codec::{
    AfWorkflowModelDefault, build_workflow_default_settings_patch_with_registry,
};
use crate::features::workflows::af_workflow_modal::AfWorkflowSave;
use crate::features::workflows::workflow_edit::{WorkflowEditOutcome, send_workflow_edits};
use crate::host_pool::{
    ActionEligibility, HostCapabilityAction, HostDispatchError, HostId, HostPoolEntrySnapshot,
    MultiHostPool,
};
use crate::inbox_pane::InboxItemView;
use crate::new_session_modal::{NewSessionSubmit, StarterIssueRevalidationRequest};
use crate::remote_attach::{ManagedSshTunnel, RemoteAttachOptions, connect_remote_desk};
use crate::secret_request_card::{SecretAnswerTicket, SecretRequestFailure, SecretRequestLoad};
use crate::server_host::leftover::keep_or_replace;
use crate::server_host::{
    ManagedDeskServer, ServerLaunchOptions, UnknownDatabaseRefused, ensure_local_desk_running,
};
use crate::thread_pane::{
    ThreadExportFormat, ThreadItemView, ThreadRoleKind, WorkItemOpError, WorkItemsUpdateKind,
};
use crate::todo_list::TodoList;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum ConnectionMode {
    Local {
        is_standalone: bool,
        identity: Option<Arc<str>>,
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
    EmptyProject {
        name: String,
        parent_dir: Option<String>,
        project_mode: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedProjectOutcome {
    pub id: Option<String>,
    pub created_path: Option<String>,
}

/// Combined network access, Tailscale, and VPN probe status loaded for mobile pairing UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkStateBundle {
    pub network: NetworkStatus,
    pub tailscale: Option<TailscaleStatus>,
    pub tailscale_error: Option<String>,
    pub vpn_probe: Option<TailscaleVpnProbe>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnarchiveQueueSummary {
    pub total: usize,
    pub held: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnarchiveQueueState {
    Loaded(UnarchiveQueueSummary),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideChatParentStatus {
    Loading,
    Available,
    Archived,
    ProjectArchived,
    Deleted,
    Unknown,
}

#[derive(Debug)]
pub struct ThreadLoadedPayload {
    pub title: String,
    pub status: String,
    pub provider: String,
    pub autonomy: Option<String>,
    pub effective_autonomy: Option<String>,
    pub limit_resume: Option<desk_protocol::LimitResume>,
    pub latest_turn_id: Option<String>,
    pub latest_limit_resets_at: Option<String>,
    pub item_error_resets_at: HashMap<String, String>,
    pub items: Vec<ThreadItemView>,
    pub item_thread_ids: HashMap<String, String>,
    pub side_chat_deliveries: HashMap<String, desk_protocol::SideChatDelivery>,
    pub side_chat_completed_answer: Option<String>,
    pub forked_from: Option<desk_protocol::ForkOrigin>,
    pub raw_item_count: usize,
    pub work_items: Vec<SessionWorkItem>,
    pub seq: u64,
    pub archived: bool,
    pub af_bound: bool,
    pub project_archived: bool,
    pub project_id: Option<String>,
    pub last_user_prompt: Option<(String, String)>,
    pub subagents: Option<desk_protocol::SubagentParentProjection>,
    pub user_questions: Vec<desk_protocol::UserQuestionItemFields>,
    pub followups: Option<desk_protocol::SessionFollowups>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmDecisionAnswerError {
    pub message: String,
    pub should_refresh: bool,
    pub is_stale: bool,
}

impl SwarmDecisionAnswerError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            should_refresh: false,
            is_stale: false,
        }
    }

    pub fn from_desk_error(err: &DeskError) -> Self {
        if err.is_request_already_settled() || err.is_request_not_found() {
            return Self {
                message: "이미 처리되었거나 사라진 질문이에요. 최신 상태를 다시 불러옵니다."
                    .to_string(),
                should_refresh: true,
                is_stale: true,
            };
        }
        if let DeskError::HttpStatus {
            status: 409,
            message,
        } = err
        {
            if err.is_host_boot_hold() {
                return Self::plain(
                    "호스트가 시작 대기 상태여서 답변을 보내지 못했어요. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
                );
            }
            return match err.api_error_code().as_deref() {
                Some("action_unavailable") => {
                    let transient_board_check = message.contains("Live board revalidation failed")
                        || message.contains("Live board refresh failed")
                        || message.contains("Live board snapshot was not valid JSON");
                    if transient_board_check {
                        Self {
                            message: "최신 작업 보드를 확인하지 못해 답변을 보내지 못했어요. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다."
                                .to_string(),
                            should_refresh: true,
                            is_stale: false,
                        }
                    } else {
                        Self {
                            message: "이미 처리되었거나 변경된 질문이에요. 최신 상태를 다시 불러옵니다."
                                .to_string(),
                            should_refresh: true,
                            is_stale: true,
                        }
                    }
                }
                Some("estop_active" | "global_hold_active" | "boot_hold_active") => Self::plain(
                    "안전 보류가 활성화되어 답변을 보낼 수 없어요. 초안은 유지됩니다.",
                ),
                _ => Self {
                    message: "질문 상태가 변경되어 답변을 보내지 못했어요. 최신 상태를 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다."
                        .to_string(),
                    should_refresh: true,
                    is_stale: false,
                },
            };
        }
        if err.is_forbidden()
            || err.is_read_only_device()
            || err.api_error_code().as_deref() == Some("owner_approval_required")
        {
            return Self::plain(
                "소유자 권한이 없는 상태에서는 답변을 보낼 수 없어요. 초안은 유지됩니다.",
            );
        }
        match err {
            DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked => Self::plain(
                "인증이 만료되어 답변을 보내지 못했어요. 다시 연결한 뒤 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::HttpStatus {
                status: 400 | 422, ..
            } => Self::plain(
                "선택한 답변 형식이 올바르지 않아요. 입력을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::HttpStatus {
                status: 404 | 405 | 501,
                ..
            } => Self::plain(
                "이 서버는 작업 질문 응답 경로를 지원하지 않아요. 초안은 유지됩니다.",
            ),
            DeskError::HttpStatus { status: 429, .. } => Self::plain(
                "요청이 많아 답변을 보내지 못했어요. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::HttpStatus {
                status: 500..=599, ..
            } => Self::plain(
                "서버 오류로 답변을 보내지 못했어요. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::HttpStatus { .. } => Self::plain(
                "답변 전송 요청이 완료되지 않았어요. 잠시 후 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::Transport(_) | DeskError::Io(_) => Self::plain(
                "서버와 연결하지 못해 답변을 보내지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
            DeskError::InvalidConfig(msg) => Self::plain(format!("답변을 보낼 수 없어요: {msg}")),
            DeskError::Protocol(_) => Self {
                message: "서버 응답을 확인하지 못했어요. 최신 상태를 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다."
                    .to_string(),
                should_refresh: true,
                is_stale: false,
            },
            DeskError::Decode(_)
            | DeskError::InstanceMismatch { .. }
            | DeskError::PtyAttachFailed { .. } => Self::plain(
                "서버 응답을 확인하지 못했어요. 최신 상태를 확인한 뒤 다시 시도해 주세요. 초안은 유지됩니다.",
            ),
        }
    }
}

pub(crate) fn resolve_side_chat_child_target(existing_child_id: Option<String>) -> Option<String> {
    existing_child_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

pub enum BackendMsg {
    ServerReady {
        generation: u64,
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
    HostStatusLoaded {
        connection: u64,
        resync_epoch: u64,
        request_seq: u64,
        result: Result<HostStatusResponse, String>,
    },
    HostModeChanged(HostMode),
    HostResumeResult(Result<HostResumeResponse, String>),
    AbortOutcome {
        card_key: String,
        outcome: AfAbortOutcome,
    },
    RetryPinnedAbort(String),
    RetryRemoteAttach,
    SwitchToLocalTarget,
    QaNodesLoaded(Result<QaNodesResponse, String>),
    QaRequestsLoaded {
        project_id: Option<String>,
        af_run: Option<String>,
        result: Result<Vec<QaRequest>, String>,
    },
    ResumableSessionsLoaded(Vec<ResumableSessionEntry>),
    SessionResumeRecoveryResult {
        session_id: String,
        result: Result<ResumeRecoveryResponse, String>,
    },
    McpPreviewLoaded {
        project_id: Option<String>,
        bot_id: Option<String>,
        servers: Vec<McpPreviewServer>,
    },
    QaActionResult(Result<(), String>),
    RequestQaRefresh {
        project_id: Option<String>,
        af_run: Option<String>,
    },
    QaResultUpdated {
        project_id: Option<String>,
        af_run: String,
    },
    OpenTaskQa(String),
    StateUpdated(Box<DeskState>),
    ConnectionSnapshotUpdated(u64, Box<DeskState>),
    StateError(String),
    RealtimeConnectionBound,
    RealtimeGapResynced,
    RealtimeResynced,
    ProvidersUpdated {
        connection: u64,
        reason: Option<String>,
    },
    ScheduleUpdated {
        bot_id: Option<String>,
    },
    AfCompositionsUpdated {
        connection: u64,
        project_id: Option<String>,
    },
    BotsEstopUpdated(Option<bool>),
    SessionsAutoRetryChanged,
    BotsListChanged {
        bot_id: Option<String>,
    },
    BotApprovalsChanged {
        bot_id: Option<String>,
    },
    OrchestratorStartedFresh(Result<Option<String>, String>),
    ProjectPmStartedFresh {
        project_id: String,
        result: Result<Option<String>, String>,
    },
    SlashCommandsLoaded {
        connection: u64,
        request_seq: u64,
        scope_key: String,
        result: Result<Vec<SlashCommand>, String>,
    },
    SideChatStarted {
        parent_session_id: String,
        created_child_session_id: Option<String>,
        had_attachments: bool,
        result: Result<String, String>,
    },
    SessionCompacted {
        connection: u64,
        session_id: String,
        request_seq: u64,
        result: Result<(), String>,
    },
    SessionCompactionPolicyPatched {
        connection: u64,
        session_id: String,
        result: Result<UsageSessionSummary, String>,
    },
    SessionExported {
        session_id: String,
        format: ThreadExportFormat,
        result: Result<SessionTranscriptExport, String>,
    },
    HomeProjectRequestStarted {
        request: u64,
        target_label: String,
        content: String,
    },
    HomeProjectRequestFinished {
        generation: u64,
        target_label: String,
        content: String,
        model_selection: Option<desk_protocol::SendMessageModelSelection>,
        result: Result<desk_protocol::HomeProjectRequestResponse, String>,
    },
    HomeProjectConfirmFinished {
        generation: u64,
        binding_id: String,
        result: Result<desk_protocol::HomeProjectRequestResponse, String>,
    },
    SelectHomeProjectTarget(Option<crate::ui_components::home_project_request::HomeProjectTarget>),
    ConfirmHomeProjectCandidate(String),
    DismissHomeProjectRequest,
    LastTurnRead {
        read: crate::previous_problem::LastTurnRead,
        answer: crate::previous_problem::LastTurn,
    },
    HiddenProblemsLoaded {
        epoch: u64,
        result: Result<Vec<String>, ()>,
    },
    HiddenProblemsSaved {
        epoch: u64,
        seq: u64,
        hiding_key: Option<String>,
        request_connection: Option<u64>,
        request_project_id: Option<String>,
        ok: bool,
    },
    SwarmBatchesLoaded {
        project_id: String,
        generation: u64,
        read_epoch: u64,
        result: Result<desk_protocol::SwarmBatchListResponse, desk_protocol::DeskError>,
    },
    SwarmBatchDetailLoaded {
        project_id: String,
        batch_id: String,
        generation: u64,
        read_epoch: u64,
        result: Result<desk_protocol::SwarmBatchDetail, desk_protocol::DeskError>,
    },
    SwarmBatchDecided {
        project_id: String,
        batch_id: String,
        action: desk_protocol::SwarmBatchDecisionAction,
        generation: u64,
        result: Result<desk_protocol::SwarmBatchDecisionResponse, desk_protocol::DeskError>,
    },
    SwarmBatchRetried {
        project_id: String,
        batch_id: String,
        generation: u64,
        result: Result<desk_protocol::SwarmBatchRetryResponse, desk_protocol::DeskError>,
    },
    SwarmBatchReviseSubmit {
        project_id: String,
        batch_id: String,
        req: desk_protocol::SwarmBatchReviseRequest,
        generation: u64,
    },
    SwarmReviseCloseIfProjectChanged(Option<String>),
    SwarmBatchRevised {
        project_id: String,
        batch_id: String,
        generation: u64,
        result: Result<desk_protocol::SwarmBatchReviseResponse, desk_protocol::DeskError>,
    },
    SwarmDecisionAnswered {
        connection: u64,
        project_id: String,
        project_generation: u64,
        batch_id: String,
        inbox_id: String,
        run_id: String,
        action_key: String,
        result: Result<(), SwarmDecisionAnswerError>,
    },
    SwarmBatchRealtime(desk_protocol::SwarmBatchRealtimeEvent),
    SelectSession(String),
    JumpToSearchHit {
        session_id: String,
        thread_id: String,
        anchor_item_id: String,
    },
    SelectProject(String),
    NavigateHome,
    NavigateConfirm,
    NavigateSettings,
    NavigateSettingsGeneral,
    NavigateSettingsModels,
    NavigateSettingsUpdates,
    SyncSidebarUpdateNotice(Option<String>),
    NavigateConnections,
    NavigateAutomations,
    SelectSchedule,
    SelectHealthStudio,
    OpenGlobalSearch,
    OpenProjectPicker,
    HealthStudioLoaded {
        request_gen: u64,
        snapshot: desk_protocol::HealthStudioSnapshot,
    },
    HillClimbRunStarted(Result<desk_protocol::StartHillClimbResponse, String>),
    ScheduleCalendarLoaded {
        request_gen: u64,
        result: Result<ScheduleCalendarResponse, String>,
    },
    OpenConnectWizard(Option<ExternalConnectorKind>),
    CloseConnectWizard,
    ConnectorsLoaded(Result<UnifiedConnectorsResponse, String>),
    ConnectorUpserted {
        request_gen: u64,
        result: Result<ExternalConnectorStatus, String>,
    },
    ConnectorOAuthStarted {
        request_gen: u64,
        result: Result<OAuthStartResponse, String>,
    },
    ConnectorActionDone(Result<String, String>),
    BotBindingsLoaded {
        bot_id: String,
        bindings: Vec<BotChannelBinding>,
    },
    BotApprovalCardsLoaded(Vec<BotApprovalCard>),
    RecheckInbox,
    InboxRechecked {
        round: u64,
        tool_request: u64,
        result: crate::inbox_pane::inbox_connection::InboxRecheck,
    },
    ToolApprovalsLoaded {
        load: crate::thread_pane::session_tool_approvals::ToolApprovalLoad,
        result: Result<
            Vec<SessionToolApprovalRecord>,
            crate::thread_pane::session_tool_approvals::ToolApprovalFailure,
        >,
    },
    AllToolApprovalsLoaded {
        request: u64,
        result: Result<
            Vec<SessionToolApprovalRecord>,
            crate::thread_pane::session_tool_approvals::ToolApprovalFailure,
        >,
    },
    ToolApprovalDecided {
        approval: SessionToolApprovalRecord,
        result: Result<
            SessionToolApprovalRecord,
            crate::thread_pane::session_tool_approvals::ToolApprovalFailure,
        >,
    },
    SessionToolApprovalChanged {
        session_id: String,
    },
    SecretRequestsLoaded {
        load: SecretRequestLoad,
        result: Result<Vec<desk_protocol::SecretRequest>, SecretRequestFailure>,
    },
    SecretRequestAnswered {
        ticket: SecretAnswerTicket,
        result: Result<desk_protocol::SecretRequestStatus, SecretRequestFailure>,
    },
    SessionSecretRequestChanged {
        session_id: String,
    },
    SessionQueueLoaded {
        request: u64,
        session_id: String,
        result: Result<Vec<QueuedMessageRecord>, String>,
    },
    SessionQueueActionResult {
        session_id: String,
        message_id: String,
        result: Result<Vec<QueuedMessageRecord>, String>,
    },
    SessionQueueChanged {
        session_id: String,
        reason: Option<String>,
    },
    OpenWebUi(Option<String>),
    ToggleTheme,
    SessionTranscriptChanged(String),
    SessionTurnProgress {
        session_id: String,
        turn_id: String,
        label: String,
        phase: Option<String>,
        heartbeat: bool,
    },
    SessionTurnFailed {
        connection: u64,
        session_id: String,
        error_code: Option<String>,
    },
    SubagentStopFailed(Arc<desk_protocol::SubagentStopPlan>),
    ThreadLoaded {
        session_id: String,
        generation: u64,
        result: Result<ThreadLoadedPayload, String>,
    },
    WorkItemsUpdated {
        session_id: String,
        request_seq: u64,
        kind: WorkItemsUpdateKind,
        target_item_id: Option<String>,
        idempotency_key: Option<String>,
        result: Result<(Vec<SessionWorkItem>, Option<u64>), WorkItemOpError>,
    },
    WorkItemHistoryLoaded {
        session_id: String,
        request_seq: u64,
        result: Result<Vec<SessionWorkItemHistoryEntry>, String>,
    },
    ChatSendFinished {
        request: u64,
        result: Result<Option<String>, crate::thread_pane::chat_send::SendFailure>,
    },
    InboxActionResult {
        item_id: String,
        result: Result<(), String>,
    },
    OpenFactorySpecChanges {
        project_id: String,
        item_id: String,
    },
    ResolvedInboxLoaded {
        generation: u64,
        request_seq: u64,
        result: Result<Vec<desk_protocol::InboxItem>, String>,
    },
    SessionQuestionRespondResult {
        session_id: String,
        request_id: String,
        result: Result<
            desk_protocol::SessionRequestRespondReceipt,
            crate::session_question_card::SessionQuestionRespondError,
        >,
    },
    AttachRetryResult {
        item_id: String,
        result: Result<String, String>,
    },
    OptimisticRemoveInboxItem(String),
    OptimisticRemoveBotApproval(String),
    OpenNewSessionModal,
    RequestStarterIssues {
        project_id: String,
        request_seq: u64,
    },
    RevalidateStarterIssue {
        project_id: String,
        number: i64,
        expected_repo: Option<String>,
        for_send: bool,
        request_seq: u64,
    },
    StarterIssuesLoaded {
        connection: u64,
        project_id: String,
        request_seq: u64,
        result: Result<
            Box<desk_protocol::StarterIssuesListResponse>,
            desk_protocol::StarterIssuesApiError,
        >,
    },
    StarterIssueRevalidated {
        connection: u64,
        project_id: String,
        number: i64,
        for_send: bool,
        request_seq: u64,
        result: Result<
            Box<desk_protocol::StarterIssueRevalidationResponse>,
            desk_protocol::StarterIssuesApiError,
        >,
    },
    OpenAddProjectModal,
    CloseAddProjectModal,
    AddProjectResult {
        request_id: u64,
        connection_gen: u64,
        result: Result<AddedProjectOutcome, Box<ProjectAddFailure>>,
    },
    DiscardProjectDraft(String),
    RequestArchiveSession {
        project_id: String,
        session_id: String,
    },
    SessionArchived {
        project_id: String,
        session_id: String,
        result: Result<WorktreeCleanupOutcome, String>,
    },
    RequestToggleSessionPin {
        session_id: String,
        pinned: bool,
    },
    SessionPinUpdated {
        session_id: String,
        connection: u64,
        seq: u64,
        pinned: bool,
        result: Result<desk_protocol::Session, String>,
    },
    SessionUnarchived {
        session_id: String,
        session_title: Option<String>,
        result: Result<(), &'static str>,
        queued: UnarchiveQueueState,
    },
    AddSideChatToParent {
        parent_session_id: String,
        answer: String,
    },
    SideChatParentChecked {
        generation: u64,
        parent_session_id: String,
        status: SideChatParentStatus,
    },
    RequestRemoveProject(String),
    ProjectRemoved {
        project_id: String,
        result: Result<(), String>,
    },
    ProjectRemoveBlocked {
        project_id: String,
        is_af_managed: bool,
        blocker: ProjectRemoveBlocker,
    },
    OpenAddBotModal,
    OpenCreateRoomModal,
    CloseAddBotModal,
    OpenBotInstructions {
        bot_id: String,
        instructions: String,
    },
    BotSettingsPatched {
        bot_id: String,
        patch_gen: u64,
        result: Result<BotChatSettings, String>,
        subagent_config: Option<BotSubagentConfig>,
    },
    BotCreated(Result<(Box<BotSummary>, Instant), String>),
    RequestDeleteBot(String),
    BotPromptFinished {
        request: u64,
        result: Result<(), String>,
    },
    BotDeleted {
        connection: u64,
        bot_id: String,
        result: Result<(), String>,
    },
    BotTemplatesLoaded(Result<BotTemplatesResponse, String>),
    BotRolePacksLoaded(Result<Vec<desk_protocol::BotRolePack>, String>),
    BotSkillReleaseInstalled {
        bot_id: String,
        result: Result<desk_protocol::InstallBotSkillReleaseResponse, String>,
    },
    BotDelegateAfCompositionsLoaded {
        connection: u64,
        request: u64,
        project_id: String,
        result: Result<Box<desk_protocol::AfCompositionListResponse>, String>,
    },
    BotDelegateAfCompleted {
        connection: u64,
        request: u64,
        target_is_room: bool,
        target_id: String,
        result: Result<desk_protocol::DelegateAfOutcome, String>,
    },
    BotCreateOptionsLoaded {
        request_seq: u64,
        connection_cycle: u64,
        result: Result<BotCreateOptionsResponse, String>,
    },
    BotImportPreviewReady(Result<Box<BotImportPreviewOutcome>, String>),
    BotImportApprovalCreated {
        intent_id: String,
        preview_sha256: String,
        policy_epoch: u64,
        result: Result<desk_protocol::InstallApprovalRecord, String>,
    },
    BotImportCommitted(Result<String, String>),
    ToggleDiffPane,
    ReloadDiffInspector {
        scope: DiffScope,
    },
    OpenQaBrowser,
    OpenQaBrowserUrl(String),
    OpenQaMobileDevice {
        platform: Option<String>,
        device_id: Option<String>,
    },
    OpenImagePreview {
        items: Vec<crate::media_preview::ChatImageRef>,
        active_index: usize,
    },
    ImagePreviewPrev,
    ImagePreviewNext,
    ImagePreviewSelect(usize),
    CloseImagePreview,
    OpenLiveSurfaceRightPanel,
    CloseLiveSurfaceRightPanel,
    SessionStarted(Result<StartSessionOutcome, String>),
    HostSessionStarted {
        host_id: HostId,
        result: Result<StartSessionOutcome, String>,
    },
    DiffLoaded {
        session_id: String,
        generation: u64,
        result: Result<DiffResult, String>,
    },
    DiffReviewSent {
        session_id: String,
        request_id: u64,
        result: Result<(), String>,
    },
    SessionFilesRestored {
        session_id: String,
        connection_generation: u64,
        result: Result<RestoreFilesResponse, String>,
    },
    OpenRestoreConfirm {
        session_id: String,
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
    SelectRoom(String),
    RoomsLoaded(Result<Vec<RoomSummary>, String>),
    RoomDetailLoaded(Result<RoomDetail, String>),
    RoomRead {
        room_id: String,
        revision: u64,
        result: Result<(RoomDetail, Option<desk_protocol::rooms::RoomReplyProgress>), String>,
    },
    RoomHoldResult(
        crate::bots_pane::room_execution_hold::Request,
        Option<desk_protocol::rooms::RoomExecutionStatus>,
    ),
    RoomDelivery {
        generation: u64,
        room_id: String,
        scope: crate::room_outbox::Session,
        pending: Result<Option<crate::room_outbox::Preview>, String>,
        result: Option<Result<Option<RoomDetail>, String>>,
    },
    RoomMessagesPageLoaded {
        room_id: String,
        before_seq: Option<String>,
        result: Result<Box<RoomMessagesPage>, String>,
    },
    RoomCreated(Result<RoomSummary, String>),
    RoomActionResult(Result<RoomDetail, String>),
    RoomMembersSaved {
        room_id: String,
        request_id: u64,
        result: Result<RoomDetail, String>,
    },
    RoomCardCommitted {
        card_id: String,
        fallback_bot_id: Option<String>,
        result: Result<Box<RoomCardCommitResult>, String>,
    },
    RoomArchived {
        generation: u64,
        result: Result<String, String>,
    },
    RoomMessageEvent {
        room_id: String,
        chain_id: Option<String>,
        state: Option<String>,
        turn_seq: Option<i64>,
        message: Option<RoomMessage>,
    },
    RoomUpdatedEvent {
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
    RoomProgressEvent(RoomProgressEvent),
    BotModelPreferencesLoaded {
        prefs: Vec<(
            String,
            Option<BotProviderPreference>,
            Option<BotProviderBinding>,
        )>,
        requested_at: Instant,
    },
    BotInstructionsSnapshotsLoaded {
        snapshots: Vec<(String, Option<String>, Option<String>)>,
        requested_at: Instant,
    },
    BotsLoaded {
        connection: u64,
        estop: bool,
        bots: Vec<BotSummary>,
        requested_at: Instant,
    },
    BotScopeLoaded {
        bot_id: String,
        runs: Vec<BotRunSummary>,
        genui_blocks: Vec<GenUiBlock>,
        routines: Vec<BotRoutineSummary>,
        workflows: Vec<WorkflowDefinitionRecord>,
        workflow_runs: Vec<WorkflowRunRecord>,
        detail_loaded: bool,
        settings: Option<BotChatSettings>,
        requested_at: Instant,
        provider_preference: Option<BotProviderPreference>,
        provider_binding: Option<BotProviderBinding>,
        subagent_config: Option<BotSubagentConfig>,
        integrations: Vec<BotIntegrationRecord>,
        automations: Vec<AutomationItemRecord>,
        skills: Vec<BotSkillItem>,
        tone_file: Option<BotToneFile>,
    },
    BotModelPatchFailed {
        bot_id: String,
        message: String,
    },
    SessionModelPatched {
        connection: u64,
        session_id: String,
        patch_gen: u64,
        provider: String,
        model: Option<String>,
        effort: Option<String>,
        service_tier: Option<String>,
        account_id: Option<String>,
        idle: bool,
    },
    SessionModelPatchFailed {
        connection: u64,
        session_id: String,
        patch_gen: u64,
        message: String,
    },
    OpenRoutineModal {
        bot_id: String,
        routine: Option<BotRoutineSummary>,
        workflows: Option<Vec<WorkflowDefinitionRecord>>,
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
    WorkflowClashed {
        latest: Box<WorkflowDefinitionRecord>,
        labels: Vec<&'static str>,
    },
    WorkflowDryRunResult(Result<WorkflowDryRunResponse, String>),
    WorkflowStepsLoaded {
        select_in_ui: bool,
        result: Result<WorkflowRunStepsResponse, String>,
    },
    BotGenUiBlockChanged(String),
    BotGenUiTriangulated {
        bot_id: String,
        block_id: String,
        result: Result<desk_protocol::BotGenUiTriangulateResult, String>,
    },
    RoomCardTriangulated {
        room_id: String,
        card_id: String,
        result: Result<desk_protocol::RoomCardTriangulateResult, String>,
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
        content: String,
    },
    BotChatProgress {
        bot_id: String,
        conversation_id: Option<String>,
        progress: BotChatProgress,
    },
    BotChatChanged {
        bot_id: String,
        conversation_id: Option<String>,
        progress: Option<BotChatProgress>,
    },
    BotScopeChanged(String),
    BotMemoryChanged {
        bot_id: String,
    },
    BotPageChanged {
        bot_id: String,
        page_id: String,
        revoked: bool,
    },
    BotPagesLoaded {
        bot_id: String,
        serial: u64,
        result: desk_protocol::bot_pages::PageView,
    },
    BotPageRevoked {
        bot_id: String,
        page_id: String,
        serial: u64,
        result: Result<(), String>,
    },
    BotDashboardLoaded {
        bot_id: String,
        serial: u64,
        result: Result<desk_protocol::parity::BotDashboardView, String>,
        revoked: bool,
        forbidden: bool,
    },
    BotMemoryLoaded {
        bot_id: String,
        serial: u64,
        result: Result<desk_protocol::parity::BotMemoryListView, String>,
        forbidden: bool,
        patch_receipt: Option<desk_protocol::parity::BotMemoryNoteView>,
    },
    BotMemoryMutationFailed {
        bot_id: String,
        serial: u64,
        edit_note_id: Option<String>,
        conflict_code: Option<String>,
        forbidden: bool,
        message: String,
    },
    ProjectMaterialsLoaded {
        project_id: String,
        serial: u64,
        result: Result<desk_protocol::parity::ProjectMaterialsListView, String>,
        forbidden: bool,
    },
    ProjectMaterialDetailLoaded {
        project_id: String,
        result: Result<desk_protocol::parity::ProjectMaterialDetailView, String>,
    },
    BotResultChecklistLoaded {
        bot_id: String,
        block_id: String,
        result: Result<desk_protocol::parity::BotResultChecklistView, (bool, String)>,
    },
    BotResultChecklistItemPatched {
        bot_id: String,
        block_id: String,
        item_id: String,
        checked: bool,
        result: Result<desk_protocol::parity::BotResultChecklistView, String>,
    },
    HarnessProgressLoaded {
        serial: u64,
        result: Result<desk_protocol::parity::HarnessProgressListView, String>,
    },
    HarnessProgressDetailLoaded {
        serial: u64,
        result: Result<desk_protocol::parity::HarnessRunView, String>,
    },
    BotSkillsLoaded {
        bot_id: String,
        skills: Vec<BotSkillItem>,
    },
    BotToneLoaded {
        bot_id: String,
        tone_file: Option<BotToneFile>,
    },
    AutomationsChanged,
    FactoryChanged(String),
    FactoryStopChanged,
    ConnectorsChanged,
    WorkflowChanged {
        bot_id: Option<String>,
        run_id: Option<String>,
    },
    BotMessagesLoaded {
        bot_id: String,
        requested_conversation_id: Option<String>,
        request_generation: Option<u64>,
        messages: Vec<BotChatMessage>,
        requested_at: Instant,
    },
    BotMessagesPageLoaded {
        bot_id: String,
        requested_conversation_id: Option<String>,
        request_generation: Option<u64>,
        before_seq: Option<String>,
        requested_at: Instant,
        result: Result<Box<BotMessagesPage>, String>,
    },
    ToolOutputBlobLoaded {
        blob_id: String,
        result: Result<Box<ToolOutputBlobResponse>, String>,
    },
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
    BotBrowserWallResolved {
        bot_id: String,
        run_id: Option<String>,
    },
    BotBrowserWallResolveFailed {
        bot_id: String,
        run_id: Option<String>,
    },
    BotsBusy(bool),
    BotsError(Option<String>),
    BotsActionResult(Result<(), String>),
    BotPromptResult(Result<(), String>),
    BotSendReadOnly,
    OpenMcpMarketplaceInstall {
        entry: Box<McpCatalogEntry>,
        existing: Option<Box<McpMarketplaceInstallView>>,
    },
    OpenCustomMcpInstall,
    OpenMcpOAuthModal(Box<McpMarketplaceInstallView>),
    CloseMcpMarketplaceInstall,
    McpMarketplaceLoaded(
        Result<
            (
                McpMarketplaceCatalogResponse,
                Vec<McpMarketplaceInstallView>,
            ),
            String,
        >,
    ),
    McpMarketplacePreviewLoaded {
        request_id: u64,
        result: Result<Box<McpMarketplacePreviewResponse>, String>,
    },
    McpMarketplacePreviewTestLoaded {
        form_rev: Option<u64>,
        result: Result<Box<McpServerTestResult>, String>,
    },
    McpMarketplaceInstalled {
        request_id: Option<u64>,
        result: Result<
            (
                Box<McpMarketplaceInstallView>,
                Vec<desk_protocol::McpVaultWarning>,
            ),
            String,
        >,
    },
    McpOAuthTokenSaved {
        request_id: u64,
        result: Result<
            (
                Box<McpMarketplaceInstallView>,
                Vec<desk_protocol::McpVaultWarning>,
            ),
            String,
        >,
    },
    McpMarketplaceActionResult {
        message: Option<String>,
        installs: Result<Vec<McpMarketplaceInstallView>, String>,
    },
    ProviderAccountsLoaded(u64, u64, Result<ProviderAccountsListResponse, String>),
    UsageLimitsLoaded(u64, u64, Result<RateLimitsResponse, String>),
    UsageRefreshFinished(u64, u64, Result<(), String>),
    FactorySettingsLoaded {
        connection: u64,
        request: u64,
        result: Result<FactorySettings, String>,
    },
    SelfImprovementSettingsLoaded {
        connection: u64,
        request: u64,
        result: Result<SelfImprovementSettings, String>,
    },
    SelfImprovementProjectLoaded {
        connection: u64,
        request: u64,
        project_id: String,
        result: Result<SelfImprovementProjectState, String>,
    },
    SelfImprovementDraftExported {
        connection: u64,
        request: u64,
        project_id: String,
        result: Result<SelfImprovementProposalExport, String>,
    },
    ProviderFailoverToast(u64, ProviderFailoverEvent),
    PersonalAssistChanged {
        connection: u64,
        revoked: bool,
    },
    PersonalCapabilityChanged {
        connection: u64,
    },
    ProviderLimitReached(u64, ProviderLimitReachedNotice),
    ProviderAccountCreated(u64, Result<(), String>),
    ProviderAccountProbeStarted(u64, u64, String),
    ProviderAccountActionResult(u64, u64, Result<(), String>),
    ProviderSettingsTabSelected(crate::provider_accounts_view::ProviderSettingsTab),
    SetProviderOwnerAutoRotate {
        generation: u64,
        provider_id: String,
        enabled: bool,
    },
    SetProviderProactiveSwitchPct {
        generation: u64,
        provider_id: String,
        pct: Option<u8>,
    },
    OpenProviderCliUpdatesTab,
    ProviderAccountImpactStarted(
        u64,
        u64,
        String,
        crate::provider_accounts_view::AccountImpactActionMode,
    ),
    ProviderAccountImpactSubmitting(
        u64,
        u64,
        String,
        crate::provider_accounts_view::AccountImpactActionMode,
    ),
    ProviderAccountImpactLoaded(
        u64,
        u64,
        String,
        crate::provider_accounts_view::AccountImpactActionMode,
        Result<desk_protocol::ProviderAccountImpactResponse, String>,
    ),
    DismissAccountImpactDialog,
    ProviderCliUpdateTriggering {
        generation: u64,
        provider_id: String,
    },
    ProviderCliUpdateLoaded {
        generation: u64,
        provider_id: String,
        result: Result<desk_protocol::ProviderCliUpdateStatus, String>,
        clear_error: bool,
    },
    ProviderCliAutoUpdateSaving {
        generation: u64,
        provider_id: String,
    },
    ProviderCliAutoUpdateSaved {
        generation: u64,
        provider_id: String,
        result: Result<desk_protocol::ProviderCliAutoUpdateSaveOutcome, String>,
    },
    RequestProviderCliAutoUpdateConsent(String),
    CancelProviderCliAutoUpdateConsent,
    ProviderCliReinstallStarted {
        generation: u64,
        root: String,
    },
    ProviderCliReinstallResult {
        generation: u64,
        provider_id: String,
        root: String,
        result: Result<(), String>,
    },
    AccountLoginCommandLoaded(u64, u64, Result<AccountLoginCommandResponse, String>),
    DismissAccountLoginCommand(u64, u64),
    SetupStatusLoaded(
        u64,
        u64,
        Result<(SetupStatusResponse, Option<String>), String>,
    ),
    SetupCompleted(
        u64,
        u64,
        crate::setup_recovery::Dispatch,
        Result<SetupCompleteResponse, desk_protocol::DeskError>,
    ),
    SetupLoginCommandLoaded {
        generation: u64,
        tool: String,
        fallback_command: String,
        result: Result<SetupLoginCommandResponse, String>,
    },
    OpenSetupView,
    OpenProviderConnect(String),
    OpenSessionLogin {
        connection: u64,
        session_id: String,
    },
    SetupUiAction(crate::setup_view::SetupAction),
    CopyProviderLoginCommand(String),
    OpenProviderLoginCommandInTerminal(AccountLoginCommandResponse),
    OpenAddAccountModal(u64),
    OpenAccountLogin(u64, String),
    OpenComposerLogin,
    RequestToggleStopAll,
    OpenRenameAliasModal(u64, String),
    CloseAddAccountModal(u64),
    OpenSettingsFromToast,
    DismissFailoverToast,
    OpenAfWorkflowModal {
        project_id: String,
        select_id: Option<String>,
    },
    CloseAfWorkflowModal,
    AfCompositionsLoaded {
        connection: u64,
        request: u64,
        project_id: String,
        result: Result<Box<AfCompositionListResponse>, String>,
    },
    AfCompositionDetailLoaded {
        connection: u64,
        request: u64,
        project_id: String,
        composition_id: String,
        result: Result<Box<desk_protocol::AfCompositionDetailResponse>, String>,
    },
    AfCompositionChecked(Result<Box<AfCheckCompositionResponse>, String>),
    AfCompositionSaved {
        save: AfWorkflowSave,
        default_error: Option<String>,
        project_id: String,
        result: Result<Box<AfSaveCompositionOutcome>, String>,
    },
    AfWorkflowModelDefaultsPatched {
        connection: u64,
        keys: Vec<String>,
        default: Option<AfWorkflowModelDefault>,
        apply_all: bool,
        result: Result<(), String>,
    },
    AfCompositionDeleted {
        project_id: String,
        result: Result<String, String>,
    },
    ReviewOutcomesLoaded {
        connection: u64,
        project_id: String,
        sequence: u64,
        result: Result<serde_json::Value, Option<u16>>,
    },
    AfReviewStatusLoaded {
        connection: u64,
        project_id: String,
        request_seq: Option<u64>,
        result: Result<Box<desk_protocol::AfReviewStatusResponse>, String>,
    },
    AfReviewConfigSaved {
        connection: u64,
        project_id: String,
        result: Result<Box<desk_protocol::AfReviewMutationResponse>, String>,
    },
    AfReviewPolicySaved {
        connection: u64,
        project_id: String,
        request_seq: Option<u64>,
        result:
            Result<Box<desk_protocol::AfReviewMutationResponse>, desk_protocol::AfReviewApiError>,
    },
    AfReviewFloorSaved {
        connection: u64,
        project_id: String,
        request_seq: Option<u64>,
        result: Result<Box<desk_protocol::AfReviewMutationResponse>, String>,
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
    OpenMobilePairing,
    CloseMobilePairing,
    ConnectionGenerationChanged,
    NetworkStatusLoaded {
        request_gen: u64,
        result: Result<NetworkStateBundle, String>,
    },
    MobilePairIssued {
        request_gen: u64,
        scope: MobileScope,
        result: Result<MobilePairResponse, String>,
    },
    TailscaleToggled {
        request_gen: u64,
        keep_busy: bool,
        result: Result<TailscaleStatus, String>,
    },
    TailscalePairIssued {
        request_gen: u64,
        result: Result<TailscalePairResponse, String>,
    },
    NetworkDeviceRevoked(Result<(String, NetworkStateBundle), String>),
    AgentConfigCliSynced {
        project_id: Option<String>,
        result: Result<AgentConfigSyncCliResponse, String>,
    },
    SettingsDocumentLoaded {
        connection: u64,
        from_patch: bool,
        lang_seq: Option<u64>,
        factory_request: u64,
        self_improvement_request: u64,
        result: Result<Box<SettingsDocument>, String>,
    },
    ProjectSettingsPatched(Result<ProjectPatchResult, String>),
    SecretsLoaded(Result<SecretsListResponse, String>),
    SecretActionDone(Result<String, String>),
    KillSwitchUpdated {
        request: crate::ui_components::factory_stop::FactoryRequest,
        response: Option<KillSwitchResponse>,
    },
    AfStateLoaded(Result<AfState, String>),
    ComputerStatusLoaded(Result<ComputerStatusDto, String>),
    BotComputerActionDone(Result<String, String>),
    BotComputerStreamUpdate(ActiveComputerSessionDto),
    UpdatesStatusLoaded(Result<UpdateStatusResponse, String>),
    UpdatesStatusLoadedWithSeq {
        connection: u64,
        seq: u64,
        result: Result<UpdateStatusResponse, String>,
    },
    UpdateNotesLoaded(Result<UpdateNotesResponse, String>),
    ImageEnginesLoaded(Result<ImageEnginesResponse, String>),
    ImageTestDone(Result<ImageTestResponse, String>),
    VoiceLocalLoaded(Result<VoiceInventoryResponse, String>),
    VoicesLoaded(Result<VoiceInventoryResponse, String>),
    GitHubConnectionLoaded(Result<GitHubConnectionResponse, String>),
    NetworkSettingsUpdated(Result<NetworkSettingsResponse, String>),
    NetworkPasswordUpdated(Result<SetNetworkPasswordResponse, String>),
    ProviderModelsRefreshed(Result<RefreshProviderModelsResponse, String>),
    TranscriptSearchLoaded {
        request_gen: u64,
        append: bool,
        result: Result<ServerTranscriptSearchResponse, String>,
    },
    UsageReportLoaded {
        connection: u64,
        request_gen: u64,
        project_id: Option<String>,
        from: Option<String>,
        to: Option<String>,
        result: Result<UsageReportResponse, String>,
    },
    UsageBreakdownLoaded {
        request_gen: u64,
        result: Result<UsageBreakdownResponse, String>,
    },
    UsageServerLimitsLoaded(u64, u64, Result<UsageLimitsResponse, String>),
    UsageBudgetsLoaded {
        connection: u64,
        request_gen: u64,
        result: Result<UsageBudgetsResponse, String>,
    },
    UsageSettingsLoaded {
        connection: u64,
        request_gen: u64,
        saved: bool,
        result: Result<UsageSettingsResponse, String>,
    },
    UsageSessionLoaded {
        connection: u64,
        session_id: String,
        request_gen: u64,
        from: Option<String>,
        to: Option<String>,
        result: Result<UsageSessionSummary, String>,
    },
    UsageProjectLoaded {
        connection: u64,
        request_gen: u64,
        project_id: String,
        result: Result<UsageProjectSummary, String>,
    },
    UsageCsvExported(Result<String, String>),
    StatusBarSessionUsageLoaded {
        connection: u64,
        session_id: String,
        conversation_id: Option<String>,
        result: Result<UsageSessionSummary, String>,
    },
    StatusBarTodayUsageLoaded {
        date_ymd: String,
        result: Result<UsageReportResponse, String>,
    },
    ProviderAccountSearch(crate::provider_accounts_view::ProviderAccountSearchAction),
    CloseGlobalSearchModal,
    Scoped {
        connection: u64,
        msg: Box<BackendMsg>,
    },
}

const ROOM_MEMBERS_OFFLINE_MESSAGE: &str =
    "서버와 연결이 끊겨 저장하지 못했어요. 다시 연결되면 저장해 주세요.";
pub(crate) const ROOM_TURN_SEQ_CONFLICT_MESSAGE: &str =
    "다른 곳에서 그룹 대화가 먼저 바뀌었어요. 최신 상태를 확인한 뒤 다시 저장해 주세요.";

fn room_members_refusal(err: &DeskError) -> String {
    let reason = match err.api_error_code().as_deref() {
        Some("room_coordinator_not_member") => {
            "그룹을 이끄는 봇이 그사이 바뀌었어요. 다시 저장해 주세요."
        }
        Some("room_turn_active") => {
            "지금 답하고 있는 봇은 뺄 수 없어요. 답이 끝난 뒤 다시 저장해 주세요."
        }
        Some("turn_seq_conflict") => ROOM_TURN_SEQ_CONFLICT_MESSAGE,
        Some("room_member_not_found") => {
            "고른 봇 가운데 없어진 봇이 있어요. 그 봇을 빼고 다시 저장해 주세요."
        }
        Some("room_member_not_eligible") => {
            "그룹에 들어올 수 없는 봇이 있어요. 그 봇을 빼고 다시 저장해 주세요."
        }
        Some("scope_paused") => {
            "그룹을 이끌 봇이 멈춰 있어요. 그 봇을 다시 켜거나 빼고 저장해 주세요."
        }
        _ => {
            return match err.refusal_message() {
                Some(detail) => format!("그룹을 저장하지 못했어요. {detail}"),
                None => "그룹을 저장하지 못했어요. 잠시 후 다시 시도해 주세요.".to_string(),
            };
        }
    };
    reason.to_string()
}

fn safe_bot_memory_load_error(err: &DeskError) -> String {
    match err {
        DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked => {
            "세션이 만료되었습니다. 다시 연결해 주세요.".to_string()
        }
        _ if err.is_forbidden() => "메모리 접근 권한이 없습니다.".to_string(),
        _ => match err.refusal_message() {
            Some(detail) => format!("메모리를 불러오지 못했어요. {detail}"),
            None => "메모리를 불러오지 못했어요. 잠시 후 다시 시도해 주세요.".to_string(),
        },
    }
}

fn safe_room_read_error(err: &DeskError) -> String {
    match err {
        DeskError::HttpStatus { status: 401, .. } | DeskError::SessionRevoked => {
            "세션이 만료되었습니다. 다시 연결해 주세요.".to_string()
        }
        _ if err.is_forbidden() => "이 방에 접근할 권한이 없습니다.".to_string(),
        _ => match err.refusal_message() {
            Some(detail) => format!("그룹 정보를 불러오지 못했어요. {detail}"),
            None => "그룹 정보를 불러오지 못했어요. 잠시 후 다시 시도해 주세요.".to_string(),
        },
    }
}

impl BackendMsg {
    fn is_connection_scoped(&self) -> bool {
        matches!(
            self,
            Self::ThreadLoaded { .. }
                | Self::WorkItemsUpdated { .. }
                | Self::WorkItemHistoryLoaded { .. }
                | Self::HostResumeResult(_)
                | Self::SubagentStopFailed(_)
                | Self::SessionUnarchived { .. }
                | Self::SideChatParentChecked { .. }
                | Self::BotsLoaded { .. }
                | Self::BotDeleted { .. }
                | Self::BotCreated(_)
                | Self::BotImportApprovalCreated { .. }
                | Self::BotImportCommitted(_)
                | Self::BotSettingsPatched { .. }
                | Self::BotGenUiTriangulated { .. }
                | Self::RoomCardTriangulated { .. }
                | Self::RoutineSaved(_)
                | Self::WorkflowSaved(_)
                | Self::WorkflowClashed { .. }
                | Self::BotScopeLoaded { .. }
                | Self::BotMessagesLoaded { .. }
                | Self::BotMessagesPageLoaded { .. }
                | Self::RoomsLoaded(_)
                | Self::RoomDetailLoaded(_)
                | Self::RoomRead { .. }
                | Self::RoomHoldResult(..)
                | Self::RoomActionResult(_)
                | Self::RoomMembersSaved { .. }
                | Self::RoomMessagesPageLoaded { .. }
                | Self::RoomCardCommitted { .. }
                | Self::RoomCreated(_)
                | Self::RoomArchived { .. }
                | Self::SessionArchived { .. }
                | Self::LastTurnRead { .. }
                | Self::BotModelPatchFailed { .. }
                | Self::BotPagesLoaded { .. }
                | Self::BotMemoryChanged { .. }
                | Self::BotPageChanged { .. }
                | Self::BotPageRevoked { .. }
                | Self::BotDashboardLoaded { .. }
                | Self::BotMemoryLoaded { .. }
                | Self::BotMemoryMutationFailed { .. }
                | Self::ProjectPmStartedFresh { .. }
                | Self::ProjectMaterialsLoaded { .. }
                | Self::ProjectMaterialDetailLoaded { .. }
                | Self::BotResultChecklistLoaded { .. }
                | Self::BotResultChecklistItemPatched { .. }
                | Self::HarnessProgressLoaded { .. }
                | Self::HarnessProgressDetailLoaded { .. }
                | Self::BotSkillsLoaded { .. }
                | Self::BotToneLoaded { .. }
                | Self::BotBindingsLoaded { .. }
                | Self::BotModelPreferencesLoaded { .. }
                | Self::BotInstructionsSnapshotsLoaded { .. }
                | Self::BotBrowserCapabilities { .. }
                | Self::BotBrowserStep(_)
                | Self::BotBrowserScreenshot { .. }
                | Self::BotBrowserWall(_)
                | Self::BotBrowserWallResolved { .. }
                | Self::BotBrowserWallResolveFailed { .. }
                | Self::ConnectorsLoaded(_)
                | Self::ConnectorUpserted { .. }
                | Self::ConnectorOAuthStarted { .. }
                | Self::ConnectorActionDone(_)
                | Self::McpPreviewLoaded { .. }
                | Self::McpMarketplaceLoaded(_)
                | Self::McpMarketplacePreviewLoaded { .. }
                | Self::McpMarketplaceInstalled { .. }
                | Self::McpMarketplacePreviewTestLoaded { .. }
                | Self::McpOAuthTokenSaved { .. }
                | Self::McpMarketplaceActionResult { .. }
                | Self::BotApprovalCardsLoaded(_)
                | Self::InboxRechecked { .. }
                | Self::ToolApprovalsLoaded { .. }
                | Self::SecretRequestsLoaded { .. }
                | Self::SecretRequestAnswered { .. }
                | Self::SessionSecretRequestChanged { .. }
                | Self::AllToolApprovalsLoaded { .. }
                | Self::ToolApprovalDecided { .. }
                | Self::SessionToolApprovalChanged { .. }
                | Self::SessionQueueLoaded { .. }
                | Self::SessionQueueActionResult { .. }
                | Self::SessionQueueChanged { .. }
                | Self::SessionTranscriptChanged(_)
                | Self::BotsActionResult(_)
                | Self::BotPromptResult(_)
                | Self::BotSendReadOnly
                | Self::BotsError(_)
                | Self::BotsBusy(_)
                | Self::FactoryChanged(_)
                | Self::FactoryStopChanged
                | Self::SessionsAutoRetryChanged
        )
    }

    pub(crate) fn for_connection(self, current: u64) -> Option<Self> {
        match self {
            Self::Scoped { connection, msg } => (connection == current).then_some(*msg),
            msg => Some(msg),
        }
    }

    pub(crate) fn is_from_previous_quota_connection(&self, current: u64) -> bool {
        match self {
            Self::AfCompositionSaved { save, .. } => save.connection != current,
            Self::ProviderAccountsLoaded(generation, ..)
            | Self::UsageLimitsLoaded(generation, ..)
            | Self::UsageRefreshFinished(generation, ..)
            | Self::UsageServerLimitsLoaded(generation, ..)
            | Self::ProviderAccountCreated(generation, _)
            | Self::ProviderAccountProbeStarted(generation, ..)
            | Self::ProviderAccountActionResult(generation, ..)
            | Self::ProviderAccountImpactStarted(generation, ..)
            | Self::ProviderAccountImpactSubmitting(generation, ..)
            | Self::ProviderAccountImpactLoaded(generation, ..)
            | Self::ProviderCliUpdateTriggering { generation, .. }
            | Self::ProviderCliUpdateLoaded { generation, .. }
            | Self::ProviderCliAutoUpdateSaving { generation, .. }
            | Self::ProviderCliAutoUpdateSaved { generation, .. }
            | Self::ProviderCliReinstallStarted { generation, .. }
            | Self::ProviderCliReinstallResult { generation, .. }
            | Self::SetProviderOwnerAutoRotate { generation, .. }
            | Self::SetProviderProactiveSwitchPct { generation, .. }
            | Self::ProviderFailoverToast(generation, _)
            | Self::ProviderLimitReached(generation, _)
            | Self::PersonalAssistChanged {
                connection: generation,
                ..
            }
            | Self::PersonalCapabilityChanged {
                connection: generation,
            }
            | Self::SessionTurnFailed {
                connection: generation,
                ..
            }
            | Self::SettingsDocumentLoaded {
                connection: generation,
                ..
            }
            | Self::UsageBudgetsLoaded {
                connection: generation,
                ..
            }
            | Self::UsageSettingsLoaded {
                connection: generation,
                ..
            }
            | Self::UsageProjectLoaded {
                connection: generation,
                ..
            }
            | Self::OpenAddAccountModal(generation)
            | Self::OpenAccountLogin(generation, _)
            | Self::OpenRenameAliasModal(generation, _)
            | Self::CloseAddAccountModal(generation)
            | Self::ServerReady { generation, .. }
            | Self::HostStatusLoaded {
                connection: generation,
                ..
            }
            | Self::SessionModelPatched {
                connection: generation,
                ..
            }
            | Self::SessionModelPatchFailed {
                connection: generation,
                ..
            }
            | Self::SessionCompacted {
                connection: generation,
                ..
            }
            | Self::SlashCommandsLoaded {
                connection: generation,
                ..
            }
            | Self::UsageSessionLoaded {
                connection: generation,
                ..
            }
            | Self::StatusBarSessionUsageLoaded {
                connection: generation,
                ..
            }
            | Self::SessionCompactionPolicyPatched {
                connection: generation,
                ..
            }
            | Self::AccountLoginCommandLoaded(generation, ..)
            | Self::ConnectionSnapshotUpdated(generation, _)
            | Self::SetupStatusLoaded(generation, ..)
            | Self::SetupCompleted(generation, ..)
            | Self::SetupLoginCommandLoaded { generation, .. }
            | Self::ProvidersUpdated {
                connection: generation,
                ..
            }
            | Self::AfCompositionsUpdated {
                connection: generation,
                ..
            }
            | Self::AfCompositionsLoaded {
                connection: generation,
                ..
            }
            | Self::AfCompositionDetailLoaded {
                connection: generation,
                ..
            }
            | Self::AfWorkflowModelDefaultsPatched {
                connection: generation,
                ..
            }
            | Self::ReviewOutcomesLoaded {
                connection: generation,
                ..
            }
            | Self::AfReviewStatusLoaded {
                connection: generation,
                ..
            }
            | Self::AfReviewConfigSaved {
                connection: generation,
                ..
            }
            | Self::AfReviewPolicySaved {
                connection: generation,
                ..
            }
            | Self::AfReviewFloorSaved {
                connection: generation,
                ..
            }
            | Self::StarterIssuesLoaded {
                connection: generation,
                ..
            }
            | Self::StarterIssueRevalidated {
                connection: generation,
                ..
            }
            | Self::SwarmDecisionAnswered {
                connection: generation,
                ..
            }
            | Self::OpenSessionLogin {
                connection: generation,
                ..
            }
            | Self::DismissAccountLoginCommand(generation, _) => *generation != current,
            _ => false,
        }
    }
}

#[cfg(test)]
fn install_desk_client(
    slot: &Mutex<Option<DeskClient>>,
    generation: &AtomicU64,
    client: &DeskClient,
) -> u64 {
    let mut slot = slot.lock().expect("client slot");
    *slot = Some(client.clone());
    generation.fetch_add(1, Ordering::AcqRel) + 1
}

#[derive(Clone)]
pub(crate) struct ScopedTx {
    tx: async_channel::Sender<BackendMsg>,
    connection: u64,
    fence: ConnectionFence,
}

impl ScopedTx {
    fn new(tx: async_channel::Sender<BackendMsg>, connection: u64, fence: ConnectionFence) -> Self {
        Self {
            tx,
            connection,
            fence,
        }
    }

    pub(crate) fn connection(&self) -> u64 {
        self.connection
    }

    fn run_if_current<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        self.fence.run_if_current(self.connection, f)
    }

    fn current(&self) -> bool {
        self.run_if_current(|| ()).is_some()
    }

    fn scope(&self, msg: BackendMsg) -> Option<BackendMsg> {
        if !msg.is_connection_scoped() {
            return Some(msg);
        }
        self.current().then(|| BackendMsg::Scoped {
            connection: self.connection,
            msg: Box::new(msg),
        })
    }

    pub(crate) async fn send(
        &self,
        msg: BackendMsg,
    ) -> std::result::Result<(), Box<async_channel::SendError<BackendMsg>>> {
        match self.scope(msg) {
            Some(msg) => self.tx.send(msg).await.map_err(Box::new),
            None => Ok(()),
        }
    }

    pub(crate) fn try_send(
        &self,
        msg: BackendMsg,
    ) -> std::result::Result<(), Box<async_channel::TrySendError<BackendMsg>>> {
        match self.scope(msg) {
            Some(msg) => self.tx.try_send(msg).map_err(Box::new),
            None => Ok(()),
        }
    }

    async fn refresh_snapshot(
        &self,
        client: &DeskClient,
        rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    ) {
        refresh_snapshot_and_emit(client, rt_slot, &self.tx).await;
    }

    async fn refresh_connectors(&self, client: &DeskClient) -> std::result::Result<(), String> {
        fetch_and_emit_connectors(client, self).await
    }
}

fn install_desk_client_with_mode(
    slot: &Mutex<Option<DeskClient>>,
    mode_slot: &Mutex<Option<ConnectionMode>>,
    generation: &AtomicU64,
    client: &DeskClient,
    mode: ConnectionMode,
) -> u64 {
    let mut slot = slot.lock().expect("client slot");
    *mode_slot.lock().expect("connection mode slot") = Some(mode);
    if let Some(prev) = slot.replace(client.clone()) {
        prev.clear_ws_connection_id();
    }
    generation.fetch_add(1, Ordering::AcqRel) + 1
}

fn host_id_for_mode(mode: &ConnectionMode) -> Option<HostId> {
    match mode {
        ConnectionMode::Local { .. } => Some(HostId::local()),
        ConnectionMode::Remote {
            destination,
            instance_id,
            ..
        } => HostId::remote(destination).or_else(|| HostId::remote(instance_id)),
    }
}

fn register_connected_in_pool(
    pool: &Mutex<MultiHostPool>,
    client: &DeskClient,
    mode: &ConnectionMode,
    host_mode: Option<HostMode>,
    tunnel: Option<ManagedSshTunnel>,
) -> Option<ManagedSshTunnel> {
    let host_id = host_id_for_mode(mode)?;
    pool.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .register_connected(
            host_id,
            client.clone(),
            mode.clone(),
            None,
            host_mode,
            tunnel,
        )
}

#[derive(Debug, Default)]
pub struct BotChatSettings {
    pub execution_mode: Option<String>,
    pub instructions_md: Option<String>,
}

type QaScope = (Option<String>, Option<String>);

#[derive(Default)]
struct BotPatchQueueEntry {
    connection: u64,
    latest_issued_gen: u64,
    latest_handled_gen: u64,
    last_completed_gen: u64,
    tx: Option<tokio::sync::mpsc::UnboundedSender<(u64, DeskClient, BotPatch)>>,
}

#[derive(Default)]
struct QuotaRequests {
    accounts: AtomicU64,
    limits: AtomicU64,
    report: AtomicU64,
    refresh: AtomicU64,
    action: AtomicU64,
    login: AtomicU64,
    setup: AtomicU64,
    setup_save: AtomicU64,
}

impl QuotaRequests {
    fn is_superseded(&self, message: &BackendMsg) -> bool {
        let (latest, request) = match message {
            BackendMsg::ProviderAccountsLoaded(_, request, _) => (&self.accounts, request),
            BackendMsg::UsageLimitsLoaded(_, request, _) => (&self.limits, request),
            BackendMsg::UsageServerLimitsLoaded(_, request, _) => (&self.report, request),
            BackendMsg::UsageRefreshFinished(_, request, _) => (&self.refresh, request),
            BackendMsg::AccountLoginCommandLoaded(_, request, _)
            | BackendMsg::DismissAccountLoginCommand(_, request) => (&self.login, request),
            BackendMsg::SetupStatusLoaded(_, request, _) => (&self.setup, request),
            BackendMsg::SetupCompleted(_, request, ..) => (&self.setup_save, request),
            _ => return false,
        };
        latest.load(Ordering::Acquire) != *request
    }
}

#[derive(Default)]
struct CompositionListRequests {
    connection: u64,
    sequence: u64,
    pending: HashMap<String, u64>,
}

impl CompositionListRequests {
    fn begin(&mut self, connection: u64, project: &str) -> u64 {
        if self.connection != connection {
            self.pending.clear();
            self.connection = connection;
        }
        self.sequence += 1;
        self.pending.insert(project.to_owned(), self.sequence);
        self.sequence
    }

    fn finish(&mut self, connection: u64, project: &str, request: u64) -> bool {
        if self.connection != connection || self.pending.get(project) != Some(&request) {
            return false;
        }
        self.pending.remove(project);
        true
    }
}

#[derive(Default)]
struct SettingsOrder {
    connection: u64,
    tail: Option<tokio::sync::oneshot::Receiver<()>>,
}

struct SettingsTurn {
    previous: Option<tokio::sync::oneshot::Receiver<()>>,
    _done: tokio::sync::oneshot::Sender<()>,
}

impl SettingsOrder {
    fn reserve(&mut self, connection: u64) -> SettingsTurn {
        let (done, next) = tokio::sync::oneshot::channel();
        let previous = self
            .tail
            .replace(next)
            .filter(|_| connection == self.connection);
        self.connection = connection;
        SettingsTurn {
            previous,
            _done: done,
        }
    }
}

impl SettingsTurn {
    async fn wait(&mut self) {
        if let Some(previous) = self.previous.take() {
            let _ = previous.await;
        }
    }
}

pub const RECONNECT_BACKOFF_INITIAL: Duration = Duration::from_secs(1);
pub const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(60);
const CRASH_POLL_INTERVAL: Duration = Duration::from_millis(250);

pub fn apply_bounded_jitter(base: Duration, seed: u64, attempt: u32, max: Duration) -> Duration {
    if base.is_zero() || max.is_zero() {
        return Duration::ZERO;
    }
    let capped_max = max.as_nanos();
    let base_nanos = base.as_nanos().min(capped_max);
    let spread = base_nanos / 5;
    let lo = base_nanos.saturating_sub(spread);
    let hi = base_nanos.saturating_add(spread).min(capped_max);
    if hi <= lo {
        let secs = (lo / 1_000_000_000) as u64;
        let subsec = (lo % 1_000_000_000) as u32;
        return Duration::new(secs, subsec).min(max);
    }
    let mut state = seed
        ^ u64::from(attempt)
            .wrapping_add(1)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mixed = u128::from(desk_protocol::resilience::splitmix64(&mut state));
    let span = hi - lo;
    let total = lo + (mixed % (span + 1));
    let secs = (total / 1_000_000_000) as u64;
    let subsec = (total % 1_000_000_000) as u32;
    Duration::new(secs, subsec).min(max)
}

/// Class A bounded exponential backoff state (`1s -> 2s -> ... -> 60s`) with explicit reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedReconnectBackoff {
    initial: Duration,
    max: Duration,
    attempt: u32,
    jitter_seed: Option<u64>,
}

impl Default for BoundedReconnectBackoff {
    fn default() -> Self {
        Self::new(RECONNECT_BACKOFF_INITIAL, RECONNECT_BACKOFF_MAX)
    }
}

impl BoundedReconnectBackoff {
    /// Creates a bounded exponential backoff starting at `initial` and capping at `max`.
    pub fn new(initial: Duration, max: Duration) -> Self {
        Self {
            initial,
            max: max.max(initial),
            attempt: 0,
            jitter_seed: None,
        }
    }

    pub fn with_jitter_seed(mut self, seed: u64) -> Self {
        self.jitter_seed = Some(seed);
        self
    }

    /// Returns the delay for the current failure attempt without advancing.
    pub fn current_delay(&self) -> Duration {
        let shift = self.attempt.min(31);
        let base = self.initial.saturating_mul(1u32 << shift).min(self.max);
        match self.jitter_seed {
            Some(seed) => apply_bounded_jitter(base, seed, self.attempt, self.max),
            None => base,
        }
    }

    /// Returns the delay for the current attempt and advances the exponential counter.
    pub fn next_delay(&mut self) -> Duration {
        let delay = self.current_delay();
        self.attempt = self.attempt.saturating_add(1);
        delay
    }

    /// Resets the backoff counter back to the initial delay after recovery or manual reconnect.
    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    /// Returns the number of consecutive failure attempts recorded since the last reset.
    #[cfg(test)]
    pub fn attempt(&self) -> u32 {
        self.attempt
    }
}

/// Configuration for crash-restart supervision and stream reconnect loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashRestartPolicy {
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub poll_interval: Duration,
    pub reset_after_uptime: Duration,
}

impl Default for CrashRestartPolicy {
    fn default() -> Self {
        Self {
            initial_backoff: RECONNECT_BACKOFF_INITIAL,
            max_backoff: RECONNECT_BACKOFF_MAX,
            poll_interval: CRASH_POLL_INTERVAL,
            reset_after_uptime: RECONNECT_BACKOFF_MAX,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackoffWaitOutcome {
    Elapsed,
    ManualReset,
    Shutdown,
}

async fn wait_backoff_or_cancel(
    delay: Duration,
    shutdown_rx: &mut watch::Receiver<bool>,
    reset_rx: &mut watch::Receiver<u64>,
) -> BackoffWaitOutcome {
    if *shutdown_rx.borrow() {
        return BackoffWaitOutcome::Shutdown;
    }
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            biased;
            res = shutdown_rx.changed() => {
                if res.is_err() || *shutdown_rx.borrow() {
                    return BackoffWaitOutcome::Shutdown;
                }
            }
            res = reset_rx.changed() => {
                return if res.is_ok() {
                    BackoffWaitOutcome::ManualReset
                } else {
                    BackoffWaitOutcome::Shutdown
                };
            }
            _ = &mut sleep => {
                return BackoffWaitOutcome::Elapsed;
            }
        }
    }
}

async fn wait_poll_or_cancel(
    interval: Duration,
    shutdown_rx: &mut watch::Receiver<bool>,
    reset_rx: &mut watch::Receiver<u64>,
) -> Option<bool> {
    if *shutdown_rx.borrow() {
        return None;
    }
    let sleep = tokio::time::sleep(interval);
    tokio::pin!(sleep);
    let mut manual_reset = false;
    loop {
        tokio::select! {
            biased;
            res = shutdown_rx.changed() => {
                if res.is_err() || *shutdown_rx.borrow() {
                    return None;
                }
            }
            res = reset_rx.changed() => {
                if res.is_err() {
                    return None;
                }
                manual_reset = true;
                return Some(manual_reset);
            }
            _ = &mut sleep => {
                return Some(manual_reset);
            }
        }
    }
}

enum ManagedServerPoll {
    Alive,
    Exited,
    Missing,
}

fn poll_managed_server_exit(slot: &Arc<Mutex<Option<ManagedDeskServer>>>) -> ManagedServerPoll {
    let mut guard = slot.lock().expect("managed server slot");
    let Some(server) = guard.as_mut() else {
        return ManagedServerPoll::Missing;
    };
    match server.try_wait_exit() {
        Ok(None) => ManagedServerPoll::Alive,
        Ok(Some(_)) | Err(_) => {
            *guard = None;
            ManagedServerPoll::Exited
        }
    }
}

struct RestartedManagedDesk {
    client: DeskClient,
    auto_discovered: bool,
    managed_server: Option<ManagedDeskServer>,
    connection_mode: ConnectionMode,
    initial_host_mode: Option<HostMode>,
}

async fn restart_local_desk_once(args: Args) -> Result<Option<RestartedManagedDesk>> {
    if args.is_remote_mode() || args.no_autostart || args.url.is_some() {
        return Ok(None);
    }
    let explicit_token = args.resolve_explicit_token()?;
    let launch_opts = launch_options_from_args(&args);
    let (discovered, managed_server) = ensure_local_desk_running(&launch_opts).await?;
    match build_from_discovered(&args, explicit_token, discovered, managed_server)? {
        ResolvedConnection::Connected(mut conn) => {
            if conn.initial_host_mode.is_none() {
                conn.initial_host_mode =
                    probe_local_host_mode(conn.client.config().base_url().as_str()).await;
            }
            Ok(Some(RestartedManagedDesk {
                client: conn.client,
                auto_discovered: conn.auto_discovered,
                managed_server: conn.managed_server,
                connection_mode: conn.connection_mode,
                initial_host_mode: conn.initial_host_mode,
            }))
        }
        ResolvedConnection::DiscoveryFailed { error } => {
            bail!("{error}")
        }
        ResolvedConnection::RemoteAttachFailed { error, .. } => {
            bail!("{error}")
        }
    }
}

struct ManagedSupervisorContext {
    managed_slot: Arc<Mutex<Option<ManagedDeskServer>>>,
    client_slot: Arc<Mutex<Option<DeskClient>>>,
    connection_mode_slot: Arc<Mutex<Option<ConnectionMode>>>,
    host_pool: Arc<Mutex<MultiHostPool>>,
    rt_slot: Arc<Mutex<Option<RealtimeHandle>>>,
    rt_gen: Arc<AtomicU64>,
    supervisor_gen: Arc<AtomicU64>,
    expected_sup_gen: u64,
    tx: async_channel::Sender<BackendMsg>,
    shutdown_rx: watch::Receiver<bool>,
    reset_rx: watch::Receiver<u64>,
    policy: CrashRestartPolicy,
    mcp_preview_cache: Arc<Mutex<McpPreviewCache>>,
}

async fn supervise_managed_server_with_restart<F, Fut>(
    mut ctx: ManagedSupervisorContext,
    mut restart_fn: F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Option<RestartedManagedDesk>>>,
{
    let mut backoff =
        BoundedReconnectBackoff::new(ctx.policy.initial_backoff, ctx.policy.max_backoff)
            .with_jitter_seed(snapshot_jitter_seed());
    let mut healthy_since = Instant::now();

    loop {
        if *ctx.shutdown_rx.borrow()
            || ctx.supervisor_gen.load(Ordering::Acquire) != ctx.expected_sup_gen
            || ctx.tx.is_closed()
        {
            return;
        }

        match poll_managed_server_exit(&ctx.managed_slot) {
            ManagedServerPoll::Alive => {
                if healthy_since.elapsed() >= ctx.policy.reset_after_uptime {
                    backoff.reset();
                }
                let Some(manual_reset) = wait_poll_or_cancel(
                    ctx.policy.poll_interval,
                    &mut ctx.shutdown_rx,
                    &mut ctx.reset_rx,
                )
                .await
                else {
                    return;
                };
                if manual_reset {
                    backoff.reset();
                }
                continue;
            }
            ManagedServerPoll::Missing => return,
            ManagedServerPoll::Exited => {}
        }

        let _ = ctx
            .tx
            .send(BackendMsg::RealtimeConnectionChanged(
                ConnectionState::Disconnected,
            ))
            .await;

        loop {
            if *ctx.shutdown_rx.borrow()
                || ctx.supervisor_gen.load(Ordering::Acquire) != ctx.expected_sup_gen
                || ctx.tx.is_closed()
            {
                return;
            }

            let delay = backoff.next_delay();
            match wait_backoff_or_cancel(delay, &mut ctx.shutdown_rx, &mut ctx.reset_rx).await {
                BackoffWaitOutcome::Shutdown => return,
                BackoffWaitOutcome::ManualReset => backoff.reset(),
                BackoffWaitOutcome::Elapsed => {}
            }

            if *ctx.shutdown_rx.borrow()
                || ctx.supervisor_gen.load(Ordering::Acquire) != ctx.expected_sup_gen
                || ctx.tx.is_closed()
            {
                return;
            }

            let already_present = ctx
                .managed_slot
                .lock()
                .expect("managed server slot")
                .is_some();
            if already_present {
                return;
            }

            match restart_fn().await {
                Ok(Some(mut restarted)) => {
                    let cancelled = *ctx.shutdown_rx.borrow()
                        || ctx.supervisor_gen.load(Ordering::Acquire) != ctx.expected_sup_gen
                        || ctx.tx.is_closed();
                    if cancelled {
                        if let Some(mut server) = restarted.managed_server.take() {
                            if server.is_adopted() {
                                let _ = tokio::task::spawn_blocking(move || server.leave_running())
                                    .await;
                            } else {
                                let _ =
                                    tokio::task::spawn_blocking(move || server.shutdown()).await;
                            }
                        }
                        return;
                    }
                    let has_managed = restarted.managed_server.is_some();
                    let prev_managed = {
                        let mut guard = ctx.managed_slot.lock().expect("managed server slot");
                        std::mem::replace(&mut *guard, restarted.managed_server)
                    };
                    if let Some(mut old) = prev_managed {
                        let _ = tokio::task::spawn_blocking(move || old.shutdown()).await;
                    }
                    let expected_rt_gen = install_desk_client_with_mode(
                        &ctx.client_slot,
                        &ctx.connection_mode_slot,
                        &ctx.rt_gen,
                        &restarted.client,
                        restarted.connection_mode.clone(),
                    );
                    ctx.mcp_preview_cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .invalidate_all();
                    if let Some(mut old_tunnel) = register_connected_in_pool(
                        &ctx.host_pool,
                        &restarted.client,
                        &restarted.connection_mode,
                        restarted.initial_host_mode,
                        None,
                    ) {
                        let _ = tokio::task::spawn_blocking(move || old_tunnel.shutdown()).await;
                    }
                    let old_rt = ctx.rt_slot.lock().expect("realtime slot").take();
                    if let Some(prev) = old_rt {
                        prev.shutdown().await;
                    }
                    let _ = ctx
                        .tx
                        .send(BackendMsg::ServerReady {
                            generation: expected_rt_gen,
                            auto_discovered: restarted.auto_discovered,
                            connection_mode: restarted.connection_mode,
                            initial_host_mode: restarted.initial_host_mode,
                        })
                        .await;
                    let rt_client = restarted.client;
                    let rt_slot_spawn = ctx.rt_slot.clone();
                    let rt_gen_spawn = ctx.rt_gen.clone();
                    let tx_spawn = ctx.tx.clone();
                    tokio::spawn(async move {
                        start_realtime_on(
                            rt_client,
                            rt_slot_spawn,
                            rt_gen_spawn,
                            expected_rt_gen,
                            tx_spawn,
                        )
                        .await;
                    });
                    healthy_since = Instant::now();
                    if !has_managed {
                        return;
                    }
                    break;
                }
                Ok(None) => return,
                Err(err) if err.is::<UnknownDatabaseRefused>() => {
                    let old_rt = ctx.rt_slot.lock().expect("realtime slot").take();
                    if let Some(prev) = old_rt {
                        prev.shutdown().await;
                    }
                    let _ = ctx
                        .tx
                        .send(BackendMsg::ServerDiscoveryFailed(err.to_string()))
                        .await;
                    return;
                }
                Err(_) => continue,
            }
        }
    }
}

fn spawn_managed_server_supervisor(
    runtime: &Runtime,
    supervisor_handle: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    ctx: ManagedSupervisorContext,
    args: Args,
) {
    let handle = runtime.spawn(async move {
        supervise_managed_server_with_restart(ctx, move || restart_local_desk_once(args.clone()))
            .await;
    });
    if let Some(old) = supervisor_handle
        .lock()
        .expect("managed supervisor handle")
        .replace(handle)
    {
        old.abort();
    }
}

struct BotComputerStreamLoop {
    client: DeskClient,
    stream_bot: String,
    conn_gen: u64,
    generation: Arc<AtomicU64>,
    tx: async_channel::Sender<BackendMsg>,
    initial_backoff: Duration,
    max_backoff: Duration,
    shutdown_rx: watch::Receiver<bool>,
    reset_rx: watch::Receiver<u64>,
}

async fn run_bot_computer_stream_loop(mut params: BotComputerStreamLoop) {
    let mut backoff = BoundedReconnectBackoff::new(params.initial_backoff, params.max_backoff)
        .with_jitter_seed(snapshot_jitter_seed());
    loop {
        if *params.shutdown_rx.borrow()
            || params.generation.load(Ordering::Acquire) != params.conn_gen
            || params.tx.is_closed()
        {
            break;
        }
        let open_outcome = tokio::select! {
            biased;
            res = params.shutdown_rx.changed() => {
                if res.is_err() || *params.shutdown_rx.borrow() {
                    return;
                }
                continue;
            }
            res = params.client.open_bot_computer_stream(&params.stream_bot) => res,
        };
        match open_outcome {
            Ok(mut sse) => {
                backoff.reset();
                loop {
                    if *params.shutdown_rx.borrow()
                        || params.generation.load(Ordering::Acquire) != params.conn_gen
                    {
                        return;
                    }
                    let next = tokio::select! {
                        biased;
                        res = params.shutdown_rx.changed() => {
                            if res.is_err() || *params.shutdown_rx.borrow() {
                                return;
                            }
                            continue;
                        }
                        ev = sse.next_event() => ev,
                    };
                    match next {
                        Ok(Some(event)) => {
                            if params
                                .tx
                                .send(BackendMsg::BotComputerStreamUpdate(event.to_session()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
            }
            Err(DeskError::SessionRevoked | DeskError::InvalidConfig(_)) => break,
            Err(DeskError::HttpStatus {
                status: 401 | 403 | 404,
                ..
            }) => break,
            Err(_) => {}
        }
        let delay = backoff.next_delay();
        match wait_backoff_or_cancel(delay, &mut params.shutdown_rx, &mut params.reset_rx).await {
            BackoffWaitOutcome::Shutdown => return,
            BackoffWaitOutcome::ManualReset => backoff.reset(),
            BackoffWaitOutcome::Elapsed => {}
        }
    }
}

type ComputerStream = (String, u64, tokio::task::JoinHandle<()>);

struct CliUpdatePollerGuard {
    pollers: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
    key: (u64, String),
}

impl CliUpdatePollerGuard {
    fn try_acquire(
        pollers: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
        generation: u64,
        provider_id: String,
    ) -> Option<Self> {
        let key = (generation, provider_id);
        let inserted = pollers
            .lock()
            .expect("cli update pollers")
            .insert(key.clone());
        if inserted {
            Some(Self { pollers, key })
        } else {
            None
        }
    }
}

impl Drop for CliUpdatePollerGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.pollers.lock() {
            guard.remove(&self.key);
        }
    }
}

const MCP_PREVIEW_CACHE_TTL: Duration = Duration::from_secs(60);

type McpPreviewCacheKey = (u64, Option<String>, Option<String>);

enum McpPreviewFetchStart {
    Hit(Vec<McpPreviewServer>),
    Coalesced,
    Fetch { epoch: u64 },
}

struct McpPreviewCacheEntry {
    cached_at: Instant,
    servers: Vec<McpPreviewServer>,
}

struct McpPreviewCache {
    epoch: u64,
    ttl: Duration,
    entries: HashMap<McpPreviewCacheKey, McpPreviewCacheEntry>,
    in_flight: HashMap<McpPreviewCacheKey, u64>,
}

impl Default for McpPreviewCache {
    fn default() -> Self {
        Self {
            epoch: 0,
            ttl: MCP_PREVIEW_CACHE_TTL,
            entries: HashMap::new(),
            in_flight: HashMap::new(),
        }
    }
}

impl McpPreviewCache {
    fn begin(
        &mut self,
        key: McpPreviewCacheKey,
        force: bool,
        now: Instant,
    ) -> McpPreviewFetchStart {
        if !force {
            if let Some(entry) = self.entries.get(&key) {
                if now.duration_since(entry.cached_at) < self.ttl {
                    return McpPreviewFetchStart::Hit(entry.servers.clone());
                }
                self.entries.remove(&key);
            }
            if self.in_flight.get(&key) == Some(&self.epoch) {
                return McpPreviewFetchStart::Coalesced;
            }
        }
        let epoch = self.epoch;
        self.in_flight.insert(key, epoch);
        McpPreviewFetchStart::Fetch { epoch }
    }

    fn finish(
        &mut self,
        epoch: u64,
        key: &McpPreviewCacheKey,
        result: Option<Vec<McpPreviewServer>>,
        still_current_gen: bool,
        now: Instant,
    ) -> bool {
        if self.in_flight.get(key) == Some(&epoch) {
            self.in_flight.remove(key);
        }
        let accept = epoch == self.epoch && still_current_gen;
        if accept && let Some(servers) = result {
            self.entries.insert(
                key.clone(),
                McpPreviewCacheEntry {
                    cached_at: now,
                    servers,
                },
            );
        }
        accept
    }

    fn invalidate_all(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.entries.clear();
        self.in_flight.clear();
    }
}

pub struct BackendController {
    pub runtime: Arc<Runtime>,
    pub ui_tx: async_channel::Sender<BackendMsg>,
    pub client_slot: Arc<Mutex<Option<DeskClient>>>,
    pub(crate) connection_mode_slot: Arc<Mutex<Option<ConnectionMode>>>,
    pub host_pool: Arc<Mutex<MultiHostPool>>,
    realtime_slot: Arc<Mutex<Option<RealtimeHandle>>>,
    pub(crate) realtime_gen: Arc<AtomicU64>,
    discovery_attempt_gen: Arc<AtomicU64>,
    tailscale_op_gen: Arc<AtomicU64>,
    network_status_gen: Arc<AtomicU64>,
    host_status_epoch: Arc<AtomicU64>,
    host_status_req_seq: AtomicU64,
    factory_settings_gen: AtomicU64,
    self_improvement_settings_gen: AtomicU64,
    self_improvement_project_gen: AtomicU64,
    self_improvement_export_gen: AtomicU64,
    work_items_req_seq: AtomicU64,
    work_items_history_req_seq: AtomicU64,
    create_options_req_seq: AtomicU64,
    resolved_inbox_seq: AtomicU64,
    settings_order: Mutex<SettingsOrder>,
    quota_requests: QuotaRequests,
    composition_lists: Mutex<CompositionListRequests>,
    managed_server_slot: Arc<Mutex<Option<ManagedDeskServer>>>,
    managed_supervisor_gen: Arc<AtomicU64>,
    managed_supervisor_handle: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    shutdown_tx: watch::Sender<bool>,
    manual_reset_tx: watch::Sender<u64>,
    active_bot_slot: Arc<Mutex<Option<String>>>,
    active_bot_conversations: Arc<Mutex<HashMap<String, String>>>,
    active_qa_scope: Arc<Mutex<Option<QaScope>>>,
    bot_patch_queues: Arc<Mutex<HashMap<String, BotPatchQueueEntry>>>,
    active_bot_patches: Arc<Mutex<HashMap<String, usize>>>,
    active_cli_update_pollers: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
    active_cli_update_triggers: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
    active_cli_auto_update_saves: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
    active_bot_model_patches: Arc<Mutex<HashMap<String, usize>>>,
    last_bot_patch_completed_at: Arc<Mutex<HashMap<String, Instant>>>,
    last_bot_model_patch_completed_at: Arc<Mutex<HashMap<String, Instant>>>,
    in_flight_script_approvals: Arc<Mutex<HashSet<(u64, String)>>>,
    read_only_script_conn_gen: Arc<Mutex<Option<u64>>>,
    computer_stream_slot: Arc<Mutex<Option<ComputerStream>>>,
    mcp_preview_cache: Arc<Mutex<McpPreviewCache>>,
    room_outbox_dir: OnceLock<std::path::PathBuf>,
}

struct ScriptApprovalInFlightGuard {
    set: Arc<Mutex<HashSet<(u64, String)>>>,
    key: (u64, String),
}

impl ScriptApprovalInFlightGuard {
    fn acquire(set: &Arc<Mutex<HashSet<(u64, String)>>>, key: (u64, String)) -> Option<Self> {
        let mut guard = set.lock().ok()?;
        if !guard.insert(key.clone()) {
            return None;
        }
        Some(Self {
            set: Arc::clone(set),
            key,
        })
    }
}

impl Drop for ScriptApprovalInFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.key);
        }
    }
}

fn is_skill_script_read_only_error(err: &DeskError) -> bool {
    if err.is_read_only_device() {
        return true;
    }
    let DeskError::HttpStatus {
        status: 403,
        message,
    } = err
    else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(message).is_ok_and(|body| {
        body["error"]["code"] == "forbidden"
            && body["error"]["message"] == "Read-only mobile session cannot decide approvals"
    })
}

fn format_skill_script_error_ko(err: &DeskError) -> String {
    if is_skill_script_read_only_error(err) {
        return crate::bots_pane::READ_ONLY_SEND_NOTICE.to_string();
    }
    if matches!(err, DeskError::Transport(_)) {
        return BOT_SEND_OFFLINE_KO.to_string();
    }
    match err.api_error_code().as_deref() {
        Some("approval_already_consumed" | "approval_already_consumed_or_mismatched") => {
            "다른 기기에서 먼저 처리했거나 스킬 상태가 바뀌었어요.".to_string()
        }
        Some("approval_not_pending") => "이미 처리된 승인 요청이에요.".to_string(),
        Some("approval_expired") => "승인 요청 시간이 지났어요. 다시 실행해 주세요.".to_string(),
        Some("project_forbidden") => "이 프로젝트의 봇에는 권한이 없어요.".to_string(),
        _ => err.to_string(),
    }
}

fn increment_bot_patch_counter(map: &Arc<Mutex<HashMap<String, usize>>>, bot_id: &str) {
    if let Ok(mut active) = map.lock() {
        *active.entry(bot_id.to_string()).or_insert(0) += 1;
    }
}

fn decrement_bot_patch_counter(map: &Arc<Mutex<HashMap<String, usize>>>, bot_id: &str) {
    if let Ok(mut active) = map.lock()
        && let Some(count) = active.get_mut(bot_id)
    {
        *count = count.saturating_sub(1);
        if *count == 0 {
            active.remove(bot_id);
        }
    }
}

fn record_bot_patch_completed(map: &Arc<Mutex<HashMap<String, Instant>>>, bot_id: &str) {
    if let Ok(mut completed) = map.lock() {
        completed.insert(bot_id.to_string(), Instant::now());
    }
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
        port: args.port,
        server_entry: args.server_entry.clone(),
        node_bin: args.node_bin.clone(),
        autostart: !args.no_autostart,
    }
}

#[cfg(test)]
fn format_discovered_server_label(home_dir: &std::path::Path, managed_pid: Option<u32>) -> String {
    match managed_pid {
        Some(pid) => format!("standalone: {} (pid {pid})", home_dir.display()),
        None => format!("auto: {}", home_dir.display()),
    }
}

async fn probe_local_host_mode(url: &str) -> Option<HostMode> {
    DeskClient::probe_health(url)
        .await
        .ok()
        .filter(|health| health.ok)
        .and_then(|health| health.host_mode)
}

async fn explicit_local_connection(url: &str, token: &str) -> Result<ResolvedConnection> {
    let client = DeskClient::new(DeskConfig::new(url, token)?)?;
    let health = DeskClient::probe_health(url)
        .await
        .ok()
        .filter(|health| health.ok);
    let identity = health
        .as_ref()
        .and_then(|h| h.instance_id.as_deref())
        .filter(|id| !id.is_empty())
        .map(|id| Arc::from(format!("local-instance:{id}")));
    let initial_host_mode = health.and_then(|h| h.host_mode);
    Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
        client,
        auto_discovered: false,
        managed_server: None,
        remote_tunnel: None,
        connection_mode: ConnectionMode::Local {
            is_standalone: false,
            identity,
        },
        initial_host_mode,
    })))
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
        return runtime.block_on(explicit_local_connection(url, token));
    }

    let launch_opts = launch_options_from_args(args);
    match runtime.block_on(ensure_local_desk_running(&launch_opts)) {
        Ok((discovered, managed_server)) => {
            let mut resolved =
                build_from_discovered(args, explicit_token, discovered, managed_server)?;
            if let ResolvedConnection::Connected(conn) = &mut resolved
                && conn.initial_host_mode.is_none()
            {
                conn.initial_host_mode = runtime.block_on(probe_local_host_mode(
                    conn.client.config().base_url().as_str(),
                ));
            }
            Ok(resolved)
        }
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
    let client = DeskClient::new(config)?;
    let managed_pid = managed_server.as_ref().map(ManagedDeskServer::pid);
    Ok(ResolvedConnection::Connected(Box::new(ConnectedDesk {
        client,
        auto_discovered: true,
        managed_server,
        remote_tunnel: None,
        connection_mode: ConnectionMode::Local {
            is_standalone: managed_pid.is_some(),
            identity: args
                .url
                .is_none()
                .then(|| Arc::from(format!("local-home:{}", discovered.home_dir.display()))),
        },
        initial_host_mode: None,
    })))
}

pub(crate) fn build_new_session_start_request(submit: NewSessionSubmit) -> StartSessionRequest {
    StartSessionRequest {
        project_id: submit.project_id,
        provider: submit.provider,
        model: submit.model,
        effort: submit.effort,
        service_tier: None,
        account_id: submit.account_id,
        autonomy: submit.autonomy,
        purpose: None,
        title: None,
        text: Some(submit.text),
        attachments: submit.attachments,
        create_worktree: None,
        work_key: submit.work_key,
        issue: submit.issue,
    }
}

fn resolve_reinstall_refresh_providers(provider_id: &str, provider_ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in provider_ids {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    let trigger = provider_id.trim();
    if !trigger.is_empty() && !out.iter().any(|existing: &String| existing == trigger) {
        out.push(trigger.to_string());
    }
    out
}

impl BackendController {
    pub fn new(runtime: Arc<Runtime>, ui_tx: async_channel::Sender<BackendMsg>) -> Self {
        let client_slot = Arc::new(Mutex::new(None));
        let realtime_slot = Arc::new(Mutex::new(None));
        let realtime_gen = Arc::new(AtomicU64::new(0));
        let tailscale_op_gen = Arc::new(AtomicU64::new(0));
        let network_status_gen = Arc::new(AtomicU64::new(0));
        let managed_server_slot = Arc::new(Mutex::new(None));
        let managed_supervisor_gen = Arc::new(AtomicU64::new(0));
        let managed_supervisor_handle = Arc::new(Mutex::new(None));
        let (shutdown_tx, _) = watch::channel(false);
        let (manual_reset_tx, _) = watch::channel(0);
        let active_bot_slot = Arc::new(Mutex::new(None));
        let active_bot_conversations = Arc::new(Mutex::new(HashMap::new()));
        let active_qa_scope = Arc::new(Mutex::new(None));
        let bot_patch_queues = Arc::new(Mutex::new(HashMap::new()));
        let active_bot_patches = Arc::new(Mutex::new(HashMap::new()));
        let active_bot_model_patches = Arc::new(Mutex::new(HashMap::new()));
        let last_bot_patch_completed_at = Arc::new(Mutex::new(HashMap::new()));
        let last_bot_model_patch_completed_at = Arc::new(Mutex::new(HashMap::new()));
        let computer_stream_slot = Arc::new(Mutex::new(None));

        Self {
            runtime,
            ui_tx,
            client_slot,
            connection_mode_slot: Arc::new(Mutex::new(None)),
            host_pool: Arc::new(Mutex::new(MultiHostPool::new())),
            realtime_slot,
            realtime_gen,
            discovery_attempt_gen: Arc::new(AtomicU64::new(0)),
            tailscale_op_gen,
            network_status_gen,
            host_status_epoch: Arc::new(AtomicU64::new(0)),
            host_status_req_seq: AtomicU64::new(0),
            factory_settings_gen: AtomicU64::new(0),
            self_improvement_settings_gen: AtomicU64::new(0),
            self_improvement_project_gen: AtomicU64::new(0),
            self_improvement_export_gen: AtomicU64::new(0),
            work_items_req_seq: AtomicU64::new(0),
            work_items_history_req_seq: AtomicU64::new(0),
            create_options_req_seq: AtomicU64::new(0),
            resolved_inbox_seq: AtomicU64::new(0),
            settings_order: Default::default(),
            quota_requests: Default::default(),
            composition_lists: Default::default(),
            managed_server_slot,
            managed_supervisor_gen,
            managed_supervisor_handle,
            shutdown_tx,
            manual_reset_tx,
            active_bot_slot,
            active_bot_conversations,
            active_qa_scope,
            active_cli_update_pollers: Arc::new(Mutex::new(std::collections::HashSet::new())),
            active_cli_update_triggers: Arc::new(Mutex::new(std::collections::HashSet::new())),
            active_cli_auto_update_saves: Arc::new(Mutex::new(std::collections::HashSet::new())),
            bot_patch_queues,
            active_bot_patches,
            active_bot_model_patches,
            last_bot_patch_completed_at,
            last_bot_model_patch_completed_at,
            in_flight_script_approvals: Arc::new(Mutex::new(HashSet::new())),
            read_only_script_conn_gen: Arc::new(Mutex::new(None)),
            computer_stream_slot,
            mcp_preview_cache: Arc::new(Mutex::new(McpPreviewCache::default())),
            room_outbox_dir: OnceLock::new(),
        }
    }

    pub fn with_room_outbox_dir(self, dir: Option<std::path::PathBuf>) -> Self {
        self.set_room_outbox_dir(dir);
        self
    }

    pub(crate) fn set_room_outbox_dir(&self, dir: Option<std::path::PathBuf>) {
        if let Some(dir) = dir.filter(|path| {
            path.to_str()
                .map_or(!path.as_os_str().is_empty(), |s| !s.trim().is_empty())
        }) {
            let _ = self.room_outbox_dir.set(dir);
        }
    }

    pub fn trigger_manual_reconnect_reset(&self) {
        self.manual_reset_tx.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub fn has_live_remote_tunnel(&self) -> bool {
        let Some(active) = self.active_host_id() else {
            return false;
        };
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .has_live_remote_tunnel_for(&active)
    }

    pub(crate) fn bump_host_status_epoch(&self) -> u64 {
        self.host_status_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn active_host_id(&self) -> Option<HostId> {
        let mode = self
            .connection_mode_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        host_id_for_mode(&mode)
    }

    pub fn shutdown_remote_tunnel(&self) {
        self.shutdown_pool_tunnels();
    }

    pub fn pool_snapshot(&self) -> Vec<HostPoolEntrySnapshot> {
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot_hosts()
    }

    pub fn check_host_action(
        &self,
        host_id: &HostId,
        action: HostCapabilityAction,
    ) -> ActionEligibility {
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check_action(host_id, action)
    }

    pub fn prepare_host_dispatch(
        &self,
        host_id: &HostId,
        action: HostCapabilityAction,
    ) -> std::result::Result<DeskClient, HostDispatchError> {
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .prepare_dispatch(host_id, action)
    }

    pub fn register_pool_host(
        &self,
        host_id: HostId,
        client: DeskClient,
        mode: ConnectionMode,
        capabilities: Option<desk_protocol::Capabilities>,
        host_mode: Option<HostMode>,
        tunnel: Option<ManagedSshTunnel>,
    ) {
        let replaced = self
            .host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .register_connected(host_id, client, mode, capabilities, host_mode, tunnel);
        if let Some(mut old_tunnel) = replaced {
            self.runtime.spawn_blocking(move || {
                old_tunnel.shutdown();
            });
        }
    }

    pub fn update_active_host_capabilities_if_current(
        &self,
        expected_gen: u64,
        capabilities: Option<desk_protocol::Capabilities>,
    ) {
        if self.connection_generation() != expected_gen {
            return;
        }
        let Some(host_id) = self.active_host_id() else {
            return;
        };
        if self.connection_generation() != expected_gen {
            return;
        }
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update_host_capabilities(&host_id, capabilities);
    }

    pub fn update_active_host_mode_if_current(&self, expected_gen: u64, host_mode: HostMode) {
        if self.connection_generation() != expected_gen {
            return;
        }
        let Some(host_id) = self.active_host_id() else {
            return;
        };
        if self.connection_generation() != expected_gen {
            return;
        }
        self.update_pool_host_mode(&host_id, host_mode);
    }

    pub fn update_pool_host_mode(&self, host_id: &HostId, host_mode: HostMode) {
        self.host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update_host_mode(host_id, host_mode);
    }

    pub fn reap_revoked_remote_tunnels(&self, reason: Option<String>) {
        let active = self.active_host_id();
        let mut tunnels = {
            let mut pool = self
                .host_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut reaped = pool.reap_revoked_remote_tunnels(reason.clone());
            if let Some(active_id) = active
                && !active_id.is_local()
                && !pool.has_live_remote_tunnel_for(&active_id)
                && let Some(tunnel) = pool.mark_disconnected(&active_id, reason)
            {
                reaped.push(tunnel);
            }
            reaped
        };
        if !tunnels.is_empty() {
            self.runtime.spawn_blocking(move || {
                for tunnel in &mut tunnels {
                    tunnel.shutdown();
                }
            });
        }
    }

    pub fn disconnect_pool_host(&self, host_id: &HostId, reason: Option<String>) {
        let tunnel = {
            let mut pool = self
                .host_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            pool.mark_disconnected(host_id, reason)
        };
        if let Some(mut old_tunnel) = tunnel {
            self.runtime.spawn_blocking(move || {
                old_tunnel.shutdown();
            });
        }
    }

    fn shutdown_pool_tunnels(&self) {
        let tunnels = self
            .host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain_all_tunnels();
        for mut tunnel in tunnels {
            tunnel.shutdown();
        }
    }

    pub fn set_managed_server(&self, server: Option<ManagedDeskServer>) {
        self.stop_managed_server_supervisor();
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

    pub fn set_managed_server_supervised(&self, server: Option<ManagedDeskServer>, args: Args) {
        self.set_managed_server(server);
        let has_managed = self
            .managed_server_slot
            .lock()
            .expect("managed server slot")
            .is_some();
        if has_managed && !args.is_remote_mode() && !args.no_autostart && args.url.is_none() {
            let expected_sup_gen = self.managed_supervisor_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let ctx = ManagedSupervisorContext {
                managed_slot: self.managed_server_slot.clone(),
                client_slot: self.client_slot.clone(),
                connection_mode_slot: self.connection_mode_slot.clone(),
                host_pool: self.host_pool.clone(),
                rt_slot: self.realtime_slot.clone(),
                rt_gen: self.realtime_gen.clone(),
                supervisor_gen: self.managed_supervisor_gen.clone(),
                expected_sup_gen,
                tx: self.ui_tx.clone(),
                shutdown_rx: self.shutdown_tx.subscribe(),
                reset_rx: self.manual_reset_tx.subscribe(),
                policy: CrashRestartPolicy::default(),
                mcp_preview_cache: self.mcp_preview_cache.clone(),
            };
            spawn_managed_server_supervisor(
                &self.runtime,
                &self.managed_supervisor_handle,
                ctx,
                args,
            );
        }
    }

    fn stop_managed_server_supervisor(&self) {
        self.managed_supervisor_gen.fetch_add(1, Ordering::AcqRel);
        if let Some(handle) = self
            .managed_supervisor_handle
            .lock()
            .expect("managed supervisor handle")
            .take()
        {
            handle.abort();
        }
    }

    pub fn shutdown_managed_server(&self) {
        self.stop_managed_server_supervisor();
        let managed = self
            .managed_server_slot
            .lock()
            .expect("managed server slot")
            .take();
        if let Some(mut server) = managed {
            server.shutdown();
            let _ = self
                .host_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .mark_disconnected(
                    &HostId::local(),
                    Some("managed local server stopped".to_string()),
                );
        }
    }

    pub(crate) fn leave_managed_server_running(&self) {
        self.stop_managed_server_supervisor();
        if let Ok(mut slot) = self.managed_server_slot.lock()
            && let Some(server) = slot.take()
        {
            server.leave_running();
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

    pub(crate) fn current_desk_client(&self) -> Option<DeskClient> {
        self.client_slot.lock().expect("client slot").clone()
    }

    pub(crate) fn shared_client_slot(&self) -> Arc<Mutex<Option<DeskClient>>> {
        self.client_slot.clone()
    }
}

pub(crate) fn lock_client_slot(
    slot: Option<&Arc<Mutex<Option<DeskClient>>>>,
) -> Result<DeskClient, String> {
    let slot = slot.ok_or_else(|| "서버 연결이 아직 초기화되지 않았습니다.".to_string())?;
    let guard = slot
        .lock()
        .map_err(|_| "클라이언트 잠금 오류".to_string())?;
    guard
        .as_ref()
        .cloned()
        .ok_or_else(|| "실행 중인 Nara 서버에 연결되어 있지 않습니다.".to_string())
}

impl BackendController {
    pub(crate) fn shared_realtime_slot(&self) -> Arc<Mutex<Option<RealtimeHandle>>> {
        self.realtime_slot.clone()
    }

    pub(crate) fn connection_generation(&self) -> u64 {
        self.realtime_gen.load(Ordering::Acquire)
    }

    pub(crate) fn is_session_revoked(&self) -> bool {
        self.client_slot
            .lock()
            .expect("client slot")
            .as_ref()
            .is_some_and(DeskClient::is_session_revoked)
    }

    pub(crate) fn client_for_view(&self, connection: u64) -> Option<DeskClient> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return None;
        }
        slot.clone()
    }

    pub(crate) fn scoped_client(&self) -> (Option<DeskClient>, ScopedTx) {
        let slot = self.client_slot.lock().expect("client slot");
        (slot.clone(), self.scoped_tx(self.connection_generation()))
    }

    fn scoped_tx(&self, connection: u64) -> ScopedTx {
        ScopedTx::new(self.ui_tx.clone(), connection, self.connection_fence())
    }

    fn quota_request(&self, connection: u64, epoch: &AtomicU64) -> Option<(u64, DeskClient)> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return None;
        }
        let client = slot.as_ref()?;
        Some((epoch.fetch_add(1, Ordering::AcqRel) + 1, client.clone()))
    }

    fn quota_request_with<T, E>(
        &self,
        connection: u64,
        epoch: &AtomicU64,
        disconnected: E,
        commit: impl FnOnce() -> Result<T, E>,
    ) -> Result<(u64, DeskClient, T), E> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return Err(disconnected);
        }
        let client = slot.as_ref().ok_or(disconnected)?.clone();
        let committed = commit()?;
        Ok((epoch.fetch_add(1, Ordering::AcqRel) + 1, client, committed))
    }

    pub(crate) fn superseded_quota_request(&self, message: &BackendMsg) -> bool {
        self.quota_requests.is_superseded(message)
    }

    pub(crate) fn latest_account_action(&self, request: u64) -> bool {
        request == self.quota_requests.action.load(Ordering::Acquire)
    }

    fn ordered_settings_client(
        &self,
        connection: u64,
        epoch: Option<&AtomicU64>,
    ) -> Option<(DeskClient, u64, SettingsTurn)> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return None;
        }
        let client = slot.as_ref()?;
        let turn = self
            .settings_order
            .lock()
            .expect("settings order")
            .reserve(connection);
        let request = epoch.map_or(0, |epoch| epoch.fetch_add(1, Ordering::AcqRel) + 1);
        Some((client.clone(), request, turn))
    }

    fn ordered_settings_document_client(
        &self,
        connection: u64,
    ) -> Option<(DeskClient, u64, u64, SettingsTurn)> {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return None;
        }
        let client = slot.as_ref()?;
        let (turn, factory_request, self_improvement_request) = {
            let mut order = self.settings_order.lock().expect("settings order");
            let turn = order.reserve(connection);
            let factory_request = self.factory_settings_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let self_improvement_request = self
                .self_improvement_settings_gen
                .fetch_add(1, Ordering::AcqRel)
                + 1;
            (turn, factory_request, self_improvement_request)
        };
        Some((
            client.clone(),
            factory_request,
            self_improvement_request,
            turn,
        ))
    }

    pub(crate) fn accepts_factory_settings(&self, connection: u64, request: u64) -> bool {
        connection == self.connection_generation()
            && request == self.factory_settings_gen.load(Ordering::Acquire)
    }

    pub(crate) fn accepts_self_improvement_settings(&self, connection: u64, request: u64) -> bool {
        connection == self.connection_generation()
            && request == self.self_improvement_settings_gen.load(Ordering::Acquire)
    }

    pub(crate) fn accepts_self_improvement_project(&self, connection: u64, request: u64) -> bool {
        connection == self.connection_generation()
            && request == self.self_improvement_project_gen.load(Ordering::Acquire)
    }

    pub(crate) fn accepts_self_improvement_export(&self, connection: u64, request: u64) -> bool {
        connection == self.connection_generation()
            && request == self.self_improvement_export_gen.load(Ordering::Acquire)
    }

    fn connection_fence(&self) -> ConnectionFence {
        ConnectionFence {
            client_slot: self.client_slot.clone(),
            generation: self.realtime_gen.clone(),
        }
    }

    fn tagged_client(&self) -> Option<(DeskClient, u64)> {
        let slot = self.client_slot.lock().expect("client");
        slot.clone()
            .map(|client| (client, self.connection_generation()))
    }

    pub fn connect_client(&self, client: DeskClient) {
        self.connect_client_with_mode(
            client,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
        );
    }

    pub fn connect_client_with_mode(&self, client: DeskClient, mode: ConnectionMode) {
        self.connect_client_with_host_state(client, mode, None, None);
    }

    pub fn connect_client_with_host_state(
        &self,
        client: DeskClient,
        mode: ConnectionMode,
        host_mode: Option<HostMode>,
        tunnel: Option<ManagedSshTunnel>,
    ) {
        self.discovery_attempt_gen.fetch_add(1, Ordering::AcqRel);
        let prev_host_id = self.active_host_id();
        let next_host_id = host_id_for_mode(&mode);
        let expected_gen = install_desk_client_with_mode(
            &self.client_slot,
            &self.connection_mode_slot,
            &self.realtime_gen,
            &client,
            mode.clone(),
        );
        let mut tunnels_to_shutdown = Vec::new();
        {
            let mut pool = self
                .host_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(prev_id) = prev_host_id
                && !prev_id.is_local()
                && next_host_id.as_ref() != Some(&prev_id)
                && let Some(prev_tunnel) =
                    pool.mark_disconnected(&prev_id, Some("switched active host".to_string()))
            {
                tunnels_to_shutdown.push(prev_tunnel);
            }
            if let Some(host_id) = next_host_id
                && let Some(replaced) =
                    pool.register_connected(host_id, client.clone(), mode, None, host_mode, tunnel)
            {
                tunnels_to_shutdown.push(replaced);
            }
        }
        if !tunnels_to_shutdown.is_empty() {
            self.runtime.spawn_blocking(move || {
                for tunnel in &mut tunnels_to_shutdown {
                    tunnel.shutdown();
                }
            });
        }
        self.start_connected_client(client, expected_gen);
    }

    pub(crate) fn adopt_initial_connection_mode(&self, mode: &ConnectionMode) {
        let _slot = self.client_slot.lock().expect("client slot");
        let mut current = self
            .connection_mode_slot
            .lock()
            .expect("connection mode slot");
        if current.is_none() {
            *current = Some(mode.clone());
        }
    }

    fn start_connected_client(&self, client: DeskClient, expected_gen: u64) {
        let old_rt = self.realtime_slot.lock().expect("realtime slot").take();
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        self.tailscale_op_gen.fetch_add(1, Ordering::AcqRel);
        self.network_status_gen.fetch_add(1, Ordering::AcqRel);
        self.host_status_epoch.fetch_add(1, Ordering::AcqRel);
        self.trigger_manual_reconnect_reset();
        self.clear_all_bot_patch_state();
        self.invalidate_mcp_preview_cache();
        let tx = self.ui_tx.clone();
        let _ = tx.try_send(BackendMsg::ConnectionGenerationChanged);

        self.runtime.spawn(async move {
            if let Some(prev) = old_rt {
                prev.shutdown().await;
            }
            start_realtime_on(client, rt_slot, rt_gen, expected_gen, tx).await;
        });
    }

    pub fn switch_to_local(&self, mut args: Args) {
        args.remote_ssh = None;
        args.remote_ssh_key = None;
        args.ssh_port = None;
        args.remote_attach_port = crate::cli::DEFAULT_REMOTE_ATTACH_PORT;
        let mut tunnels = self
            .host_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .disconnect_all_remote(Some("switched to local host".to_string()));
        if !tunnels.is_empty() {
            self.runtime.spawn_blocking(move || {
                for tunnel in &mut tunnels {
                    tunnel.shutdown();
                }
            });
        }
        self.retry_discovery(args);
    }

    pub fn retry_discovery(&self, args: Args) {
        let attempt_gen = self.discovery_attempt_gen.fetch_add(1, Ordering::AcqRel) + 1;
        self.stop_managed_server_supervisor();
        self.trigger_manual_reconnect_reset();
        let prev_mode = {
            let mut slot = self.client_slot.lock().expect("client slot");
            self.realtime_gen.fetch_add(1, Ordering::AcqRel);
            if let Some(prev) = slot.take() {
                prev.clear_ws_connection_id();
            }
            self.connection_mode_slot
                .lock()
                .expect("connection mode slot")
                .take()
        };
        let target_host_id = if args.is_remote_mode() {
            args.remote_ssh.as_deref().and_then(HostId::remote)
        } else {
            Some(HostId::local())
        };
        let mut stale_tunnels = Vec::new();
        {
            let mut pool = self
                .host_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(prev_id) = prev_mode.as_ref().and_then(host_id_for_mode)
                && target_host_id.as_ref() != Some(&prev_id)
                && !prev_id.is_local()
                && let Some(tunnel) =
                    pool.mark_disconnected(&prev_id, Some("switched target host".to_string()))
            {
                stale_tunnels.push(tunnel);
            }
            if let Some(target_id) = target_host_id.clone()
                && let Some(tunnel) = pool.mark_connecting(target_id)
            {
                stale_tunnels.push(tunnel);
            }
        }
        if !stale_tunnels.is_empty() {
            self.runtime.spawn_blocking(move || {
                for tunnel in &mut stale_tunnels {
                    tunnel.shutdown();
                }
            });
        }
        self.clear_all_bot_patch_state();
        self.invalidate_mcp_preview_cache();
        let tx = self.ui_tx.clone();
        let runtime_handle = self.runtime.handle().clone();
        let client_slot = self.client_slot.clone();
        let connection_mode_slot = self.connection_mode_slot.clone();
        let host_pool = self.host_pool.clone();
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        let discovery_attempt_gen = self.discovery_attempt_gen.clone();
        let managed_slot = self.managed_server_slot.clone();
        let supervisor_gen = self.managed_supervisor_gen.clone();
        let supervisor_handle = self.managed_supervisor_handle.clone();
        let mcp_preview_cache = self.mcp_preview_cache.clone();
        let shutdown_rx = self.shutdown_tx.subscribe();
        let reset_rx = self.manual_reset_tx.subscribe();

        self.runtime.spawn(async move {
            if args.is_remote_mode() {
                let opts = match RemoteAttachOptions::from_args(&args) {
                    Ok(o) => o,
                    Err(err) => {
                        if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                            return;
                        }
                        let destination = args.remote_ssh.clone().unwrap_or_default();
                        if let Some(host_id) = HostId::remote(&destination) {
                            let old = host_pool
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .mark_disconnected(&host_id, Some(err.to_string()));
                            if let Some(mut tunnel) = old {
                                let _ =
                                    tokio::task::spawn_blocking(move || tunnel.shutdown()).await;
                            }
                        }
                        let _ = tx
                            .send(BackendMsg::RemoteAttachFailed {
                                destination,
                                reason: err.to_string(),
                            })
                            .await;
                        return;
                    }
                };
                let destination = opts.destination.clone();
                match connect_remote_desk(&opts, Some(tx.clone())).await {
                    Ok(mut attached) => {
                        if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                            let _ = tokio::task::spawn_blocking(move || attached.tunnel.shutdown())
                                .await;
                            return;
                        }
                        let remote_mode = ConnectionMode::Remote {
                            destination: attached.destination.clone(),
                            instance_id: attached.instance_id.clone(),
                            local_port: attached.local_port,
                        };
                        let expected_gen = install_desk_client_with_mode(
                            &client_slot,
                            &connection_mode_slot,
                            &rt_gen,
                            &attached.client,
                            remote_mode.clone(),
                        );
                        if let Some(mut old_pool_tunnel) = register_connected_in_pool(
                            &host_pool,
                            &attached.client,
                            &remote_mode,
                            attached.host_mode,
                            Some(attached.tunnel),
                        ) {
                            let _ = tokio::task::spawn_blocking(move || {
                                old_pool_tunnel.shutdown();
                            })
                            .await;
                        }
                        let old_rt = rt_slot.lock().expect("realtime slot").take();
                        if let Some(prev) = old_rt {
                            prev.shutdown().await;
                        }
                        let _ = tx
                            .send(BackendMsg::ServerReady {
                                generation: expected_gen,
                                auto_discovered: false,
                                connection_mode: ConnectionMode::Remote {
                                    destination: attached.destination,
                                    instance_id: attached.instance_id,
                                    local_port: attached.local_port,
                                },
                                initial_host_mode: attached.host_mode,
                            })
                            .await;
                        start_realtime_on(attached.client, rt_slot, rt_gen, expected_gen, tx).await;
                    }
                    Err(err) => {
                        if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                            return;
                        }
                        if let Some(host_id) = HostId::remote(&destination) {
                            let old = host_pool
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .mark_disconnected(&host_id, Some(err.to_string()));
                            if let Some(mut tunnel) = old {
                                let _ =
                                    tokio::task::spawn_blocking(move || tunnel.shutdown()).await;
                            }
                        }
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
                    if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                        return;
                    }
                    let _ = host_pool
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .mark_disconnected(&HostId::local(), Some(err.to_string()));
                    let _ = tx
                        .send(BackendMsg::ServerDiscoveryFailed(err.to_string()))
                        .await;
                    return;
                }
            };
            let mut found_pid = None;
            let resolved = if let (Some(url), Some(token)) = (&args.url, &explicit_token) {
                explicit_local_connection(url, token).await
            } else {
                let launch_opts = launch_options_from_args(&args);
                match ensure_local_desk_running(&launch_opts).await {
                    Ok((discovered, managed_server)) => {
                        found_pid = Some(discovered.server_pid);
                        let mut built = build_from_discovered(
                            &args,
                            explicit_token,
                            discovered,
                            managed_server,
                        );
                        if let Ok(ResolvedConnection::Connected(conn)) = &mut built
                            && conn.initial_host_mode.is_none()
                        {
                            conn.initial_host_mode =
                                probe_local_host_mode(conn.client.config().base_url().as_str())
                                    .await;
                        }
                        built
                    }
                    Err(err) => Err(err),
                }
            };
            match resolved {
                Ok(ResolvedConnection::Connected(mut conn)) => {
                    if *shutdown_rx.borrow()
                        || shutdown_rx.has_changed().unwrap_or(false)
                        || discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen
                    {
                        if let Some(mut managed) = conn.managed_server.take() {
                            let is_active_shared_pid = found_pid.is_some_and(|pid| {
                                managed_slot
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .as_ref()
                                    .is_some_and(|cur| cur.pid() == pid)
                            });
                            if managed.is_adopted() || is_active_shared_pid {
                                let _ =
                                    tokio::task::spawn_blocking(move || managed.leave_running())
                                        .await;
                            } else {
                                let _ =
                                    tokio::task::spawn_blocking(move || managed.shutdown()).await;
                            }
                        }
                        if let Some(mut tunnel) = conn.remote_tunnel.take() {
                            let _ = tokio::task::spawn_blocking(move || tunnel.shutdown()).await;
                        }
                        return;
                    }
                    let ConnectedDesk {
                        client,
                        auto_discovered,
                        managed_server,
                        remote_tunnel,
                        mut connection_mode,
                        initial_host_mode,
                    } = *conn;
                    let (has_managed, prev_managed) = {
                        let mut guard = managed_slot.lock().unwrap_or_else(PoisonError::into_inner);
                        let replaced = keep_or_replace(&mut guard, managed_server, found_pid);
                        (guard.is_some(), replaced)
                    };
                    if let ConnectionMode::Local { is_standalone, .. } = &mut connection_mode {
                        *is_standalone = has_managed;
                    }
                    if let Some(mut old) = prev_managed {
                        let _ = tokio::task::spawn_blocking(move || old.shutdown()).await;
                    }
                    let expected_gen = install_desk_client_with_mode(
                        &client_slot,
                        &connection_mode_slot,
                        &rt_gen,
                        &client,
                        connection_mode.clone(),
                    );
                    if let Some(mut old_pool_tunnel) = register_connected_in_pool(
                        &host_pool,
                        &client,
                        &connection_mode,
                        initial_host_mode,
                        remote_tunnel,
                    ) {
                        let _ = tokio::task::spawn_blocking(move || {
                            old_pool_tunnel.shutdown();
                        })
                        .await;
                    }
                    let old_rt = rt_slot.lock().expect("realtime slot").take();
                    if let Some(prev) = old_rt {
                        prev.shutdown().await;
                    }
                    let _ = tx
                        .send(BackendMsg::ServerReady {
                            generation: expected_gen,
                            auto_discovered,
                            connection_mode,
                            initial_host_mode,
                        })
                        .await;
                    if has_managed && !args.no_autostart && args.url.is_none() {
                        let expected_sup_gen = supervisor_gen.fetch_add(1, Ordering::AcqRel) + 1;
                        let ctx = ManagedSupervisorContext {
                            managed_slot: managed_slot.clone(),
                            client_slot: client_slot.clone(),
                            connection_mode_slot: connection_mode_slot.clone(),
                            host_pool: host_pool.clone(),
                            rt_slot: rt_slot.clone(),
                            rt_gen: rt_gen.clone(),
                            supervisor_gen: supervisor_gen.clone(),
                            expected_sup_gen,
                            tx: tx.clone(),
                            shutdown_rx: shutdown_rx.clone(),
                            reset_rx: reset_rx.clone(),
                            policy: CrashRestartPolicy::default(),
                            mcp_preview_cache: mcp_preview_cache.clone(),
                        };
                        let args_for_sup = args.clone();
                        let sup_handle = runtime_handle.spawn(async move {
                            supervise_managed_server_with_restart(ctx, move || {
                                restart_local_desk_once(args_for_sup.clone())
                            })
                            .await;
                        });
                        if let Some(old_sup) = supervisor_handle
                            .lock()
                            .expect("managed supervisor handle")
                            .replace(sup_handle)
                        {
                            old_sup.abort();
                        }
                    }
                    start_realtime_on(client, rt_slot, rt_gen, expected_gen, tx).await;
                }
                Ok(ResolvedConnection::DiscoveryFailed { error }) => {
                    if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                        return;
                    }
                    let _ = host_pool
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .mark_disconnected(&HostId::local(), Some(error.clone()));
                    let _ = tx.send(BackendMsg::ServerDiscoveryFailed(error)).await;
                }
                Ok(ResolvedConnection::RemoteAttachFailed { destination, error }) => {
                    if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                        return;
                    }
                    if let Some(host_id) = HostId::remote(&destination) {
                        let old = host_pool
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .mark_disconnected(&host_id, Some(error.clone()));
                        if let Some(mut tunnel) = old {
                            let _ = tokio::task::spawn_blocking(move || tunnel.shutdown()).await;
                        }
                    }
                    let _ = tx
                        .send(BackendMsg::RemoteAttachFailed {
                            destination,
                            reason: error,
                        })
                        .await;
                }
                Err(err) => {
                    if discovery_attempt_gen.load(Ordering::Acquire) != attempt_gen {
                        return;
                    }
                    let _ = host_pool
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .mark_disconnected(&HostId::local(), Some(err.to_string()));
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

    pub fn send_diff_review(
        &self,
        session_id: String,
        request_id: u64,
        client_message_id: String,
        text: String,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::DiffReviewSent {
                session_id,
                request_id,
                result: Err("server_disconnected".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = match client
                .send_session_message_with_client_id(
                    &session_id,
                    &text,
                    desk_protocol::WhenBusy::Queue,
                    &client_message_id,
                )
                .await
            {
                Ok(resp) => {
                    if resp.is_accepted_delivery() {
                        Ok(())
                    } else {
                        Err("unknown_delivery".to_string())
                    }
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::DiffReviewSent {
                    session_id,
                    request_id,
                    result,
                })
                .await;
        });
    }

    pub fn restore_session_files(
        &self,
        session_id: String,
        connection_generation: u64,
        req: RestoreFilesRequest,
    ) {
        let Some(client) = self.client_for_view(connection_generation) else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionFilesRestored {
                session_id,
                connection_generation,
                result: Err("server_disconnected".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .post_session_restore(&session_id, &req)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::SessionFilesRestored {
                    session_id,
                    connection_generation,
                    result,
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
                .map(cap_session_file_content)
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
        let (Some(client), tx) = self.scoped_client() else {
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .get_session_snapshot(&session_id, None)
                .await
                .map_err(|e| e.to_string())
                .and_then(|snap| {
                    if snap.session.id != session_id {
                        return Err("요청한 세션의 대화 기록을 불러오지 못했습니다.".to_string());
                    }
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
                    let last_user_prompt = snap.items.iter().rev().find_map(|rec| {
                        let Item::UserMessage(u) = &rec.item else {
                            return None;
                        };
                        let id = rec.item.id().unwrap_or("item").to_string();
                        let raw_text = if u.side_chat_delivery.is_some() {
                            desk_protocol::strip_side_chat_header(&u.input.text)
                        } else {
                            u.input.text.as_str()
                        };
                        Some((id, sanitize_user_prompt(raw_text)))
                    });
                    let mut item_thread_ids = HashMap::new();
                    let mut side_chat_deliveries = HashMap::new();
                    for rec in &snap.items {
                        if let Some(id) = rec.item.id()
                            && !rec.thread_id.is_empty()
                        {
                            item_thread_ids.insert(id.to_string(), rec.thread_id.clone());
                            item_thread_ids.insert(format!("hooks-{id}"), rec.thread_id.clone());
                        }
                        if let Item::UserMessage(u) = &rec.item
                            && let Some(delivery) = u.side_chat_delivery.clone()
                        {
                            side_chat_deliveries.insert(u.id.clone(), delivery);
                        }
                    }
                    let side_chat_completed_answer = if snap
                        .session
                        .forked_from
                        .as_ref()
                        .and_then(|f| f.kind.as_deref())
                        == Some("side_chat")
                    {
                        last_completed_side_chat_answer(&snap)
                    } else {
                        None
                    };
                    let forked_from = snap.session.forked_from.clone();
                    let provider = snap.session.provider.clone();
                    let autonomy = snap.session.autonomy.clone();
                    let effective_autonomy = snap.session.effective_autonomy.clone();
                    let limit_resume = snap.session.limit_resume.clone();
                    let (item_error_resets_at, latest_turn_id, latest_limit_resets_at) =
                        extract_error_resets_at(&snap);
                    let user_questions: Vec<desk_protocol::UserQuestionItemFields> = snap
                        .items
                        .iter()
                        .filter_map(|rec| rec.item.as_user_question())
                        .collect();
                    let views = build_thread_items(&snap);
                    let subagents = Some(build_subagent_projection(&snap));
                    let followups = desk_protocol::latest_followups_from_snapshot(&snap);
                    let work_items = snap.work_items;
                    let seq = snap.seq;
                    let archived = snap
                        .session
                        .archived_at
                        .as_deref()
                        .is_some_and(|v| !v.trim().is_empty());
                    let af_bound =
                        crate::thread_pane::session_tool_approvals::is_af_bound(&snap.session);
                    let project_archived = snap.project_archived;
                    let project_id = snap.session.project_id.clone();
                    Ok(ThreadLoadedPayload {
                        title,
                        status,
                        provider,
                        autonomy,
                        effective_autonomy,
                        limit_resume,
                        latest_turn_id,
                        latest_limit_resets_at,
                        item_error_resets_at,
                        items: views,
                        item_thread_ids,
                        side_chat_deliveries,
                        side_chat_completed_answer,
                        forked_from,
                        raw_item_count,
                        work_items,
                        seq,
                        archived,
                        af_bound,
                        project_archived,
                        project_id,
                        last_user_prompt,
                        subagents,
                        user_questions,
                        followups,
                    })
                });
            let _ = tx
                .send(BackendMsg::ThreadLoaded {
                    session_id,
                    generation,
                    result: res,
                })
                .await;
        });
    }

    pub fn advance_work_items_req_seq(&self) -> u64 {
        self.work_items_req_seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn load_session_work_items(&self, session_id: String) {
        self.load_session_work_items_with_kind(session_id, WorkItemsUpdateKind::Load);
    }

    pub fn load_session_work_items_after_conflict(&self, session_id: String) {
        self.load_session_work_items_with_kind(session_id, WorkItemsUpdateKind::ConflictRefresh);
    }

    fn load_session_work_items_with_kind(&self, session_id: String, kind: WorkItemsUpdateKind) {
        let request_seq = self.work_items_req_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkItemsUpdated {
                session_id,
                request_seq,
                kind,
                target_item_id: None,
                idempotency_key: None,
                result: Err(work_item_disconnected_error()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .get_session_work_items(&session_id)
                .await
                .map(|resp| (resp.work_items, resp.seq))
                .map_err(|e| build_work_item_op_error(&e));
            let _ = tx
                .send(BackendMsg::WorkItemsUpdated {
                    session_id,
                    request_seq,
                    kind,
                    target_item_id: None,
                    idempotency_key: None,
                    result: res,
                })
                .await;
        });
    }

    pub fn create_work_item(
        &self,
        session_id: String,
        title: String,
        verbatim_constraint: Option<String>,
        idempotency_key: String,
    ) {
        let request_seq = self.work_items_req_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkItemsUpdated {
                session_id,
                request_seq,
                kind: WorkItemsUpdateKind::Create,
                target_item_id: None,
                idempotency_key: Some(idempotency_key),
                result: Err(work_item_disconnected_error()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .create_session_work_item(
                    &session_id,
                    &title,
                    verbatim_constraint.as_deref(),
                    Some(&idempotency_key),
                )
                .await
                .map(|resp| (resp.work_items, resp.seq))
                .map_err(|e| build_work_item_op_error(&e));
            let _ = tx
                .send(BackendMsg::WorkItemsUpdated {
                    session_id,
                    request_seq,
                    kind: WorkItemsUpdateKind::Create,
                    target_item_id: None,
                    idempotency_key: Some(idempotency_key),
                    result: res,
                })
                .await;
        });
    }

    pub fn load_session_work_item_history(&self, session_id: String) {
        let request_seq = self
            .work_items_history_req_seq
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkItemHistoryLoaded {
                session_id,
                request_seq,
                result: Err(
                    "서버와 연결되지 않았습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요."
                        .to_string(),
                ),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .get_session_work_item_history(&session_id)
                .await
                .map(|resp| resp.history)
                .map_err(|e| format_work_item_error_ko(&e));
            let _ = tx
                .send(BackendMsg::WorkItemHistoryLoaded {
                    session_id,
                    request_seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn transition_work_item(
        &self,
        session_id: String,
        item_id: String,
        status: String,
        evidence_ref: Option<String>,
        expected_revision: i64,
    ) {
        let request_seq = self.work_items_req_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkItemsUpdated {
                session_id,
                request_seq,
                kind: WorkItemsUpdateKind::Transition,
                target_item_id: Some(item_id),
                idempotency_key: None,
                result: Err(work_item_disconnected_error()),
            });
            return;
        };
        let target_item_id = Some(item_id.clone());
        self.runtime.spawn(async move {
            let res = client
                .transition_session_work_item(
                    &session_id,
                    &item_id,
                    &status,
                    evidence_ref.as_deref(),
                    expected_revision,
                )
                .await
                .map(|resp| (resp.work_items, resp.seq))
                .map_err(|e| build_work_item_op_error(&e));
            let _ = tx
                .send(BackendMsg::WorkItemsUpdated {
                    session_id,
                    request_seq,
                    kind: WorkItemsUpdateKind::Transition,
                    target_item_id,
                    idempotency_key: None,
                    result: res,
                })
                .await;
        });
    }

    pub fn interrupt_subagent(
        &self,
        connection: u64,
        plan: Arc<desk_protocol::SubagentStopPlan>,
    ) -> bool {
        let Some(client) = self.client_for_view(connection) else {
            return false;
        };
        if client.is_session_revoked() {
            return false;
        }
        let tx = self.scoped_tx(connection);
        self.runtime.spawn(async move {
            if tx.current() && client.stop_subagent(&plan).await.is_err() {
                let _ = tx.send(BackendMsg::SubagentStopFailed(plan)).await;
            }
        });
        true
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

    pub fn compact_session(&self, session_id: String, request_seq: u64) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionCompacted {
                connection,
                session_id,
                request_seq,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let result = match client.compact_session(&session_id).await {
                Ok(()) => {
                    refresh_connection_snapshot(
                        &client,
                        &rt_slot,
                        &tx,
                        Some((&active_connection, connection)),
                    )
                    .await;
                    let usage_result = client
                        .get_usage_session(&session_id)
                        .await
                        .map_err(|err| err.to_string());
                    let _ = tx
                        .send(BackendMsg::StatusBarSessionUsageLoaded {
                            connection,
                            session_id: session_id.clone(),
                            conversation_id: None,
                            result: usage_result,
                        })
                        .await;
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::SessionCompacted {
                    connection,
                    session_id,
                    request_seq,
                    result,
                })
                .await;
        });
    }

    pub fn update_session_compaction_policy(
        &self,
        connection: u64,
        session_id: String,
        request: UpdateSessionRequest,
    ) {
        let Some(client) = self.client_for_view(connection) else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionCompactionPolicyPatched {
                    connection,
                    session_id,
                    result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let result = match client.update_session(&session_id, &request).await {
                Ok(_) => {
                    refresh_connection_snapshot(
                        &client,
                        &rt_slot,
                        &tx,
                        Some((&active_connection, connection)),
                    )
                    .await;
                    client
                        .get_usage_session(&session_id)
                        .await
                        .map_err(|err| err.to_string())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::SessionCompactionPolicyPatched {
                    connection,
                    session_id,
                    result,
                })
                .await;
        });
    }

    pub fn load_session_tool_approvals(
        &self,
        load: crate::thread_pane::session_tool_approvals::ToolApprovalLoad,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ToolApprovalsLoaded {
                load,
                result: Err(
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::Unreachable,
                ),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .list_session_tool_approvals(&load.session_id, None)
                .await
                .map_err(|err| {
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::from(&err)
                });
            let _ = tx
                .send(BackendMsg::ToolApprovalsLoaded { load, result })
                .await;
        });
    }

    pub fn load_pending_tool_approvals(&self, request: u64) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::AllToolApprovalsLoaded {
                request,
                result: Err(
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::Unreachable,
                ),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .list_tool_approvals(None, Some("pending"))
                .await
                .map_err(|err| {
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::from(&err)
                });
            let _ = tx
                .send(BackendMsg::AllToolApprovalsLoaded { request, result })
                .await;
        });
    }

    pub fn decide_session_tool_approval(&self, approval: SessionToolApprovalRecord, approve: bool) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ToolApprovalDecided {
                approval,
                result: Err(
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::Unreachable,
                ),
            });
            return;
        };
        let decision = if approve { "approve" } else { "deny" };
        self.runtime.spawn(async move {
            let result = client
                .decide_session_tool_approval(
                    &approval.session_id,
                    &approval.approval_id,
                    decision,
                    &approval.action_hash,
                    None,
                )
                .await
                .map_err(|err| {
                    crate::thread_pane::session_tool_approvals::ToolApprovalFailure::from(&err)
                });
            let _ = tx
                .send(BackendMsg::ToolApprovalDecided { approval, result })
                .await;
        });
    }

    pub fn load_secret_requests(&self, load: SecretRequestLoad) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::SecretRequestsLoaded {
                load,
                result: Err(SecretRequestFailure::Unconfirmed),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .list_secret_requests(&load.session_id)
                .await
                .map_err(|err| SecretRequestFailure::from(&err));
            let _ = tx
                .send(BackendMsg::SecretRequestsLoaded { load, result })
                .await;
        });
    }

    pub fn answer_secret_request(
        &self,
        ticket: SecretAnswerTicket,
        answer: desk_protocol::SecretRequestAnswer,
    ) {
        let tx = self.scoped_tx(ticket.connection_generation);
        let Some(client) = self.client_for_view(ticket.connection_generation) else {
            let _ = tx.try_send(BackendMsg::SecretRequestAnswered {
                ticket,
                result: Err(SecretRequestFailure::NotSaved),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .answer_secret_request(&ticket.session_id, &ticket.request_id, answer)
                .await
                .map(|answered| answered.status)
                .map_err(|err| SecretRequestFailure::from(&err));
            let _ = tx
                .send(BackendMsg::SecretRequestAnswered { ticket, result })
                .await;
        });
    }

    pub fn lookup_side_chat_parent(&self, parent_session_id: String) {
        let (client, tx) = self.scoped_client();
        let generation = tx.connection();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::SideChatParentChecked {
                generation,
                parent_session_id,
                status: SideChatParentStatus::Unknown,
            });
            return;
        };
        self.runtime.spawn(async move {
            let status = match client
                .get_session_snapshot(&parent_session_id, Some(1))
                .await
            {
                Ok(snap) => {
                    if snap
                        .session
                        .archived_at
                        .as_deref()
                        .is_some_and(|v| !v.trim().is_empty())
                        || format!("{:?}", snap.session.status).eq_ignore_ascii_case("archived")
                    {
                        SideChatParentStatus::Archived
                    } else if snap.project_archived {
                        SideChatParentStatus::ProjectArchived
                    } else {
                        SideChatParentStatus::Available
                    }
                }
                Err(DeskError::HttpStatus { status: 404, .. }) => SideChatParentStatus::Deleted,
                Err(err) if err.api_error_code().as_deref() == Some("session_not_found") => {
                    SideChatParentStatus::Deleted
                }
                Err(_) => SideChatParentStatus::Unknown,
            };
            let _ = tx
                .send(BackendMsg::SideChatParentChecked {
                    generation,
                    parent_session_id,
                    status,
                })
                .await;
        });
    }

    pub fn load_session_queue(&self, session_id: String, request: u64) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let result = client.list_session_queue(&session_id).await.map_err(|err| {
                sanitize_queue_error_ko(
                    &err,
                    "대기 중인 메시지를 불러오지 못했어요. 잠시 뒤 다시 확인해 주세요.",
                )
            });
            let _ = tx
                .send(BackendMsg::SessionQueueLoaded {
                    request,
                    session_id,
                    result,
                })
                .await;
        });
    }

    pub fn edit_session_queue_message(&self, session_id: String, message_id: String, text: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::SessionQueueActionResult {
                session_id,
                message_id,
                result: Err("서버에 연결되지 않았어요.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .edit_session_queue_message(&session_id, &message_id, &text)
                .await
                .map_err(|err| {
                    sanitize_queue_error_ko(
                        &err,
                        "대기 메시지를 수정하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
                    )
                });
            let _ = tx
                .send(BackendMsg::SessionQueueActionResult {
                    session_id,
                    message_id,
                    result,
                })
                .await;
        });
    }

    pub fn delete_session_queue_message(&self, session_id: String, message_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::SessionQueueActionResult {
                session_id,
                message_id,
                result: Err("서버에 연결되지 않았어요.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .delete_session_queue_message(&session_id, &message_id)
                .await
                .map_err(|err| {
                    sanitize_queue_error_ko(
                        &err,
                        "대기 메시지를 삭제하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
                    )
                });
            let _ = tx
                .send(BackendMsg::SessionQueueActionResult {
                    session_id,
                    message_id,
                    result,
                })
                .await;
        });
    }

    pub fn send_now_session_queue_message(&self, session_id: String, message_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::SessionQueueActionResult {
                session_id,
                message_id,
                result: Err("서버에 연결되지 않았어요.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .send_now_session_queue_message(&session_id, &message_id)
                .await
                .map(|resp| resp.messages)
                .map_err(|err| {
                    sanitize_queue_error_ko(
                        &err,
                        "대기 메시지를 지금 보내지 못했어요. 잠시 뒤 다시 시도해 주세요.",
                    )
                });
            let ok = result.is_ok();
            let _ = tx
                .send(BackendMsg::SessionQueueActionResult {
                    session_id: session_id.clone(),
                    message_id,
                    result,
                })
                .await;
            if ok {
                let _ = tx
                    .send(BackendMsg::SessionTranscriptChanged(session_id))
                    .await;
            }
        });
    }

    pub fn export_session(&self, session_id: String, format: ThreadExportFormat) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionExported {
                session_id,
                format,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .export_session(&session_id)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::SessionExported {
                    session_id,
                    format,
                    result,
                })
                .await;
        });
    }

    pub fn start_side_chat(
        &self,
        session_id: String,
        question: Option<String>,
        attachments: Vec<desk_protocol::MessageAttachment>,
        existing_child_id: Option<String>,
    ) {
        let had_attachments = !attachments.is_empty();
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SideChatStarted {
                parent_session_id: session_id,
                created_child_session_id: existing_child_id,
                had_attachments,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let (child_id, result) = if !had_attachments {
                let req = StartSideChatRequest {
                    question,
                    turn_id: None,
                };
                match client.start_side_chat(&session_id, &req).await {
                    Ok(res) => {
                        refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                        (Some(res.session_id.clone()), Ok(res.session_id))
                    }
                    Err(err) => (None, Err(err.to_string())),
                }
            } else {
                let ensured_child = match resolve_side_chat_child_target(existing_child_id) {
                    Some(cid) => Ok(cid),
                    None => {
                        let req = StartSideChatRequest {
                            question: None,
                            turn_id: None,
                        };
                        client
                            .start_side_chat(&session_id, &req)
                            .await
                            .map(|res| res.session_id)
                            .map_err(|err| err.to_string())
                    }
                };
                match ensured_child {
                    Ok(child_session_id) => {
                        let text = question.unwrap_or_default();
                        match client
                            .send_session_message_with_attachments(
                                &child_session_id,
                                &text,
                                &attachments,
                                desk_protocol::WhenBusy::Queue,
                            )
                            .await
                        {
                            Ok(_) => {
                                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                                (Some(child_session_id.clone()), Ok(child_session_id))
                            }
                            Err(err) => (Some(child_session_id), Err(err.to_string())),
                        }
                    }
                    Err(err) => (None, Err(err)),
                }
            };
            let _ = tx
                .send(BackendMsg::SideChatStarted {
                    parent_session_id: session_id,
                    created_child_session_id: child_id,
                    had_attachments,
                    result,
                })
                .await;
        });
    }

    pub fn load_session_slash_commands(
        &self,
        connection: u64,
        request_seq: u64,
        scope_key: String,
        session_id: String,
        provider: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SlashCommandsLoaded {
                connection,
                request_seq,
                scope_key,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .list_session_slash_commands(&session_id, provider.as_deref())
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::SlashCommandsLoaded {
                    connection,
                    request_seq,
                    scope_key,
                    result,
                })
                .await;
        });
    }

    pub fn load_project_slash_commands(
        &self,
        connection: u64,
        request_seq: u64,
        scope_key: String,
        project_id: String,
        provider: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SlashCommandsLoaded {
                connection,
                request_seq,
                scope_key,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .list_project_slash_commands(&project_id, provider.as_deref())
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::SlashCommandsLoaded {
                    connection,
                    request_seq,
                    scope_key,
                    result,
                })
                .await;
        });
    }

    pub fn load_global_slash_commands(
        &self,
        connection: u64,
        request_seq: u64,
        scope_key: String,
        provider: Option<String>,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::SlashCommandsLoaded {
                connection,
                request_seq,
                scope_key,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .list_global_slash_commands(provider.as_deref())
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::SlashCommandsLoaded {
                    connection,
                    request_seq,
                    scope_key,
                    result,
                })
                .await;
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
        if let Some((pid, fi_id)) = item
            .redirects_deny_to_factory_spec_feedback(approve)
            .then(|| item.factory_spec_target())
            .flatten()
        {
            let _ = self.ui_tx.try_send(BackendMsg::OpenFactorySpecChanges {
                project_id: pid,
                item_id: fi_id,
            });
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::InboxActionResult {
                item_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let kind_norm = item.kind.trim().to_ascii_lowercase();
            let res = if kind_norm == "spec_approval" {
                if let Some((pid, fi_id)) = item.factory_spec_target() {
                    match client
                        .decide_factory_item_spec(&pid, &fi_id, "approve", None, None)
                        .await
                    {
                        Ok(_) => {
                            let _ = client
                                .resolve_inbox_item(
                                    &item.id,
                                    serde_json::json!({
                                        "approved": true,
                                        "decision": "approve",
                                    }),
                                )
                                .await;
                            Ok(())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                } else {
                    client
                        .resolve_inbox_item(
                            &item.id,
                            serde_json::json!({
                                "approved": approve,
                                "decision": if approve { "approve" } else { "changes_requested" },
                            }),
                        )
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            } else if let (Some(sid), Some(req_id)) = (&item.session_id, &item.request_id) {
                let payload = if kind_norm == "question" {
                    if approve {
                        RuntimeResponse::Answer {
                            answers: std::collections::BTreeMap::from([(
                                "default".to_string(),
                                vec!["approve".to_string()],
                            )]),
                        }
                    } else {
                        RuntimeResponse::Cancel
                    }
                } else {
                    let decision = if approve {
                        ApprovalDecision::AllowOnce
                    } else {
                        ApprovalDecision::Deny
                    };
                    RuntimeResponse::Approval {
                        decision,
                        message: None,
                        decided_by: Some(ApprovalDecider::User),
                    }
                };
                client
                    .respond_session_request(sid, req_id, payload)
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

    pub fn respond_session_question(
        &self,
        inbox_id: String,
        session_id: String,
        request_id: String,
        response: RuntimeResponse,
    ) {
        if inbox_id.starts_with("af:") {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionQuestionRespondResult {
                    session_id,
                    request_id,
                    result: Err(
                        crate::session_question_card::SessionQuestionRespondError::plain(
                            "자동 검증으로 관리되는 항목은 직접 응답할 수 없습니다.",
                        ),
                    ),
                });
            return;
        }
        if desk_protocol::validate_session_question_identifier(&session_id, "sessionId").is_err()
            || desk_protocol::validate_session_question_identifier(&request_id, "requestId")
                .is_err()
        {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionQuestionRespondResult {
                    session_id,
                    request_id,
                    result: Err(
                        crate::session_question_card::SessionQuestionRespondError::plain(
                            "질문 요청 식별자가 올바르지 않습니다.",
                        ),
                    ),
                });
            return;
        }
        if !matches!(
            response,
            RuntimeResponse::Answer { .. } | RuntimeResponse::Cancel
        ) {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionQuestionRespondResult {
                    session_id,
                    request_id,
                    result: Err(
                        crate::session_question_card::SessionQuestionRespondError::plain(
                            "질문 요청은 답변 또는 취소만 전송할 수 있습니다.",
                        ),
                    ),
                });
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionQuestionRespondResult {
                    session_id,
                    request_id,
                    result: Err(
                        crate::session_question_card::SessionQuestionRespondError::plain(
                            "Nara 서버에 연결되지 않았습니다.",
                        ),
                    ),
                });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = client
                .respond_session_request_receipt(&session_id, &request_id, response)
                .await
                .map_err(|err| {
                    crate::session_question_card::SessionQuestionRespondError::from_desk_error(&err)
                });
            if res.is_ok() || res.as_ref().is_err_and(|err| err.should_refresh) {
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            }
            let _ = tx
                .send(BackendMsg::SessionQuestionRespondResult {
                    session_id,
                    request_id,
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
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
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

    pub fn retry_af_attach(&self, item_id: String, target: AfAttachRetryRequest) {
        if !item_id.starts_with("af:")
            || target.project.trim().is_empty()
            || target.card.trim().is_empty()
        {
            let _ = self.ui_tx.try_send(BackendMsg::AttachRetryResult {
                item_id,
                result: Err("다시 붙이기 대상 정보가 올바르지 않습니다.".to_string()),
            });
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AttachRetryResult {
                item_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = match client.retry_af_attach(&target).await {
                Ok(resp) if resp.ok => Ok(format_attach_retry_cleared(&resp.cleared)),
                Ok(_) => Err("다시 붙이기 요청이 완료되지 않았습니다.".to_string()),
                Err(err) => Err(format_attach_retry_error(&err)),
            };
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            let _ = tx
                .send(BackendMsg::AttachRetryResult {
                    item_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn add_project(&self, source: AddProjectSource, request_id: u64) -> u64 {
        let Some((client, connection_gen)) = self.tagged_client() else {
            let connection_gen = self.connection_generation();
            let _ = self.ui_tx.try_send(BackendMsg::AddProjectResult {
                request_id,
                connection_gen,
                result: Err(Box::new(ProjectAddFailure::plain(
                    "Nara 서버에 연결되지 않았습니다.",
                ))),
            });
            return connection_gen;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let result = execute_add_project(
                &client,
                &rt_slot,
                &tx,
                Some((rt_gen.as_ref(), connection_gen)),
                source,
            )
            .await;
            let _ = tx
                .send(BackendMsg::AddProjectResult {
                    request_id,
                    connection_gen,
                    result,
                })
                .await;
        });
        connection_gen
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

    pub fn start_fresh_orchestrator(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::OrchestratorStartedFresh(Err(
                    "Nara 서버에 연결되지 않았습니다.".to_string(),
                )));
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = match client.start_fresh_orchestrator().await {
                Ok(new_sid) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    Ok(new_sid)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::OrchestratorStartedFresh(result)).await;
        });
    }

    pub fn start_fresh_project_pm(&self, project_id: String, session_id: String) {
        let (client, tx) = self.scoped_client();
        let raw_tx = self.ui_tx.clone();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ProjectPmStartedFresh {
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = match client
                .start_fresh_project_pm(&project_id, &session_id)
                .await
            {
                Ok(new_sid) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &raw_tx).await;
                    Ok(new_sid)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::ProjectPmStartedFresh { project_id, result })
                .await;
        });
    }

    pub fn send_home_project_request(
        self: &Arc<Self>,
        generation: u64,
        chat_request_id: Option<u64>,
        target_label: String,
        req: desk_protocol::HomeProjectRequestBody,
    ) {
        let cycle = {
            let slot = self.client_slot.lock().expect("client");
            slot.as_ref()
                .filter(|client| {
                    self.connection_generation() == generation && !client.gate().is_revoked()
                })
                .map(|client| client.gate().connection_cycle())
        };
        let Some(cycle) = cycle else {
            let err_msg = "서버 연결이 바뀌어 요청을 보내지 않았어요.".to_string();
            if let Some(request) = chat_request_id {
                let _ = self.ui_tx.try_send(BackendMsg::ChatSendFinished {
                    request,
                    result: Err(crate::thread_pane::chat_send::SendFailure::ConnectionChanged),
                });
            }
            let _ = self.ui_tx.try_send(BackendMsg::HomeProjectRequestFinished {
                generation,
                target_label,
                content: req.content,
                model_selection: req.model_selection,
                result: Err(err_msg),
            });
            return;
        };
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let content = req.content.clone();
            let model_selection = req.model_selection.clone();
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| {
                        backend.connection_generation() == generation
                            && client.gate().connection_cycle() == cycle
                            && !client.gate().is_revoked()
                    })
                    .cloned()
            };
            let Some(client) = client else {
                let err_msg = "서버 연결이 바뀌어 요청을 보내지 않았어요.".to_string();
                if let Some(request) = chat_request_id {
                    let _ = backend
                        .ui_tx
                        .send(BackendMsg::ChatSendFinished {
                            request,
                            result: Err(
                                crate::thread_pane::chat_send::SendFailure::ConnectionChanged,
                            ),
                        })
                        .await;
                }
                let _ = backend
                    .ui_tx
                    .send(BackendMsg::HomeProjectRequestFinished {
                        generation,
                        target_label,
                        content,
                        model_selection,
                        result: Err(err_msg),
                    })
                    .await;
                return;
            };
            let result = match client.send_home_project_request(&req).await {
                Ok(resp) => {
                    if matches!(
                        resp,
                        desk_protocol::HomeProjectRequestResponse::DirectRouted { .. }
                    ) && let Some(active_client) = backend.client_for_view(generation)
                    {
                        refresh_connection_snapshot(
                            &active_client,
                            &backend.realtime_slot,
                            &backend.ui_tx,
                            Some((&backend.realtime_gen, generation)),
                        )
                        .await;
                    }
                    Ok(resp)
                }
                Err(err) => Err(err.to_string()),
            };
            if let Some(request) = chat_request_id {
                let send_result = match &result {
                    Ok(_) => Ok(None),
                    Err(msg) => Err(crate::thread_pane::chat_send::SendFailure::Rejected(
                        msg.clone(),
                    )),
                };
                let _ = backend
                    .ui_tx
                    .send(BackendMsg::ChatSendFinished {
                        request,
                        result: send_result,
                    })
                    .await;
            }
            let _ = backend
                .ui_tx
                .send(BackendMsg::HomeProjectRequestFinished {
                    generation,
                    target_label,
                    content,
                    model_selection,
                    result,
                })
                .await;
        });
    }

    pub(crate) fn read_last_turn(&self, read: crate::previous_problem::LastTurnRead) -> bool {
        let Some((client, connection)) = self.tagged_client() else {
            return false;
        };
        let tx = self.scoped_tx(connection);
        self.runtime.spawn(async move {
            let answer = client
                .get_session_snapshot(read.session_id(), Some(1))
                .await
                .ok()
                .as_ref()
                .map_or(
                    crate::previous_problem::LastTurn::Unreadable,
                    crate::previous_problem::last_turn,
                );
            let _ = tx.send(BackendMsg::LastTurnRead { read, answer }).await;
        });
        true
    }

    pub(crate) fn load_hidden_problems(&self, path: std::path::PathBuf, epoch: u64) {
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                crate::previous_problem::read_hidden_file(&path).map_err(|_| ())
            })
            .await
            .unwrap_or(Err(()));
            let _ = tx
                .send(BackendMsg::HiddenProblemsLoaded { epoch, result })
                .await;
        });
    }

    pub(crate) fn save_hidden_problems(&self, save: crate::previous_problem::HiddenSave) {
        let tx = self.ui_tx.clone();
        let epoch = save.epoch;
        let seq = save.seq;
        let hiding_key = save.hiding_key;
        let request_connection = save.request_connection;
        let request_project_id = save.request_project_id;
        let path = save.path;
        let hidden = save.hidden;
        self.runtime.spawn(async move {
            let ok = tokio::task::spawn_blocking(move || {
                crate::previous_problem::write_hidden_file_atomic(&path, &hidden).is_ok()
            })
            .await
            .unwrap_or(false);
            let _ = tx
                .send(BackendMsg::HiddenProblemsSaved {
                    epoch,
                    seq,
                    hiding_key,
                    request_connection,
                    request_project_id,
                    ok,
                })
                .await;
        });
    }

    pub fn load_swarm_batches(
        self: &Arc<Self>,
        project_id: String,
        generation: u64,
        read_epoch: u64,
    ) {
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            };
            let result = match client {
                Some(client) => {
                    client
                        .list_swarm_batches(
                            &project_id,
                            desk_protocol::SwarmBatchStateFilter::All,
                            Some(50),
                        )
                        .await
                }
                None => Err(desk_protocol::DeskError::SessionRevoked),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::SwarmBatchesLoaded {
                    project_id,
                    generation,
                    read_epoch,
                    result,
                })
                .await;
        });
    }

    pub fn inspect_swarm_batch(
        self: &Arc<Self>,
        project_id: String,
        batch_id: String,
        generation: u64,
        read_epoch: u64,
    ) {
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            };
            let result = match client {
                Some(client) => client.inspect_swarm_batch(&project_id, &batch_id).await,
                None => Err(desk_protocol::DeskError::SessionRevoked),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::SwarmBatchDetailLoaded {
                    project_id,
                    batch_id,
                    generation,
                    read_epoch,
                    result,
                })
                .await;
        });
    }

    pub fn decide_swarm_batch(
        self: &Arc<Self>,
        project_id: String,
        batch_id: String,
        plan_sha: String,
        action: desk_protocol::SwarmBatchDecisionAction,
        generation: u64,
        compositions_shown: bool,
    ) {
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            };
            let result = match client {
                Some(client) => {
                    client
                        .decide_shown_swarm_batch(
                            &project_id,
                            &batch_id,
                            &plan_sha,
                            action,
                            compositions_shown,
                        )
                        .await
                }
                None => Err(desk_protocol::DeskError::SessionRevoked),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::SwarmBatchDecided {
                    project_id,
                    batch_id,
                    action,
                    generation,
                    result,
                })
                .await;
        });
    }

    pub fn retry_swarm_batch(
        self: &Arc<Self>,
        project_id: String,
        batch_id: String,
        plan_sha: String,
        slice_refs: Vec<String>,
        generation: u64,
    ) {
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            };
            let result = match client {
                Some(client) => {
                    client
                        .retry_swarm_batch(&project_id, &batch_id, &plan_sha, &slice_refs)
                        .await
                }
                None => Err(desk_protocol::DeskError::SessionRevoked),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::SwarmBatchRetried {
                    project_id,
                    batch_id,
                    generation,
                    result,
                })
                .await;
        });
    }

    pub fn revise_swarm_batch(
        self: &Arc<Self>,
        project_id: String,
        batch_id: String,
        req: desk_protocol::SwarmBatchReviseRequest,
        generation: u64,
    ) {
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            };
            let result = match client {
                Some(client) => {
                    client
                        .revise_swarm_batch(&project_id, &batch_id, &req)
                        .await
                }
                None => Err(desk_protocol::DeskError::SessionRevoked),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::SwarmBatchRevised {
                    project_id,
                    batch_id,
                    generation,
                    result,
                })
                .await;
        });
    }

    pub fn answer_swarm_decision(
        &self,
        connection: u64,
        project_generation: u64,
        batch_id: String,
        decision: desk_protocol::orchestration::swarm_batches::SwarmDecision,
        response: RuntimeResponse,
    ) {
        let project_id = decision.project_id.clone();
        let inbox_id = decision.inbox_id.clone();
        let run_id = decision.run_id.clone();
        let action_key = decision.action_key.clone();

        if !inbox_id.starts_with("af:")
            || project_id.trim().is_empty()
            || run_id.trim().is_empty()
            || action_key.trim().is_empty()
            || batch_id.trim().is_empty()
        {
            let _ = self.ui_tx.try_send(BackendMsg::SwarmDecisionAnswered {
                connection,
                project_id,
                project_generation,
                batch_id,
                inbox_id,
                run_id,
                action_key,
                result: Err(SwarmDecisionAnswerError::plain(
                    "작업 질문 식별자가 올바르지 않아 답변을 보낼 수 없어요.",
                )),
            });
            return;
        }

        if !matches!(response, RuntimeResponse::Answer { .. }) {
            let _ = self.ui_tx.try_send(BackendMsg::SwarmDecisionAnswered {
                connection,
                project_id,
                project_generation,
                batch_id,
                inbox_id,
                run_id,
                action_key,
                result: Err(SwarmDecisionAnswerError::plain(
                    "작업 질문은 선택지 또는 허용된 직접 답변만 보낼 수 있어요.",
                )),
            });
            return;
        }

        let client = {
            let slot = self.client_slot.lock().expect("client");
            if self.connection_generation() != connection {
                None
            } else {
                slot.as_ref()
                    .filter(|client| !client.gate().is_revoked())
                    .cloned()
            }
        };
        let Some(client) = client else {
            let _ = self.ui_tx.try_send(BackendMsg::SwarmDecisionAnswered {
                connection,
                project_id,
                project_generation,
                batch_id,
                inbox_id,
                run_id,
                action_key,
                result: Err(SwarmDecisionAnswerError::plain(
                    "서버 연결이 변경되었거나 끊어져 답변을 보내지 못했어요. 초안은 유지됩니다.",
                )),
            });
            return;
        };

        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = Arc::clone(&self.realtime_gen);
        self.runtime.spawn(async move {
            if active_connection.load(Ordering::Acquire) != connection || client.gate().is_revoked()
            {
                let _ = tx
                    .send(BackendMsg::SwarmDecisionAnswered {
                        connection,
                        project_id,
                        project_generation,
                        batch_id,
                        inbox_id,
                        run_id,
                        action_key,
                        result: Err(SwarmDecisionAnswerError::plain(
                            "서버 연결이 변경되어 답변을 보내지 않았어요. 초안은 유지됩니다.",
                        )),
                    })
                    .await;
                return;
            }

            let res = client
                .answer_swarm_decision(&decision, &response)
                .await
                .map_err(|err| SwarmDecisionAnswerError::from_desk_error(&err));

            if active_connection.load(Ordering::Acquire) == connection
                && !client.gate().is_revoked()
                && (res.is_ok() || res.as_ref().is_err_and(|err| err.should_refresh))
            {
                refresh_connection_snapshot(
                    &client,
                    &rt_slot,
                    &tx,
                    Some((&active_connection, connection)),
                )
                .await;
                if let Ok(af) = client.get_af_state().await
                    && active_connection.load(Ordering::Acquire) == connection
                {
                    let _ = tx.send(BackendMsg::AfStateLoaded(Ok(af))).await;
                }
            }

            let _ = tx
                .send(BackendMsg::SwarmDecisionAnswered {
                    connection,
                    project_id,
                    project_generation,
                    batch_id,
                    inbox_id,
                    run_id,
                    action_key,
                    result: res,
                })
                .await;
        });
    }

    pub fn confirm_home_project_request(
        self: &Arc<Self>,
        generation: u64,
        binding_id: String,
        req: desk_protocol::ConfirmHomeProjectRequestBody,
    ) {
        let cycle = {
            let slot = self.client_slot.lock().expect("client");
            slot.as_ref()
                .filter(|client| {
                    self.connection_generation() == generation && !client.gate().is_revoked()
                })
                .map(|client| client.gate().connection_cycle())
        };
        let Some(cycle) = cycle else {
            let _ = self.ui_tx.try_send(BackendMsg::HomeProjectConfirmFinished {
                generation,
                binding_id,
                result: Err("서버 연결이 바뀌어 요청을 보내지 않았어요.".to_string()),
            });
            return;
        };
        let backend = Arc::clone(self);
        self.runtime.spawn(async move {
            let client = {
                let slot = backend.client_slot.lock().expect("client");
                slot.as_ref()
                    .filter(|client| {
                        backend.connection_generation() == generation
                            && client.gate().connection_cycle() == cycle
                            && !client.gate().is_revoked()
                    })
                    .cloned()
            };
            let Some(client) = client else {
                let _ = backend
                    .ui_tx
                    .send(BackendMsg::HomeProjectConfirmFinished {
                        generation,
                        binding_id,
                        result: Err("서버 연결이 바뀌어 요청을 보내지 않았어요.".to_string()),
                    })
                    .await;
                return;
            };
            let result = match client.confirm_home_project_request(&binding_id, &req).await {
                Ok(resp) => {
                    if matches!(
                        resp,
                        desk_protocol::HomeProjectRequestResponse::DirectRouted { .. }
                    ) && let Some(active_client) = backend.client_for_view(generation)
                    {
                        refresh_connection_snapshot(
                            &active_client,
                            &backend.realtime_slot,
                            &backend.ui_tx,
                            Some((&backend.realtime_gen, generation)),
                        )
                        .await;
                    }
                    Ok(resp)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = backend
                .ui_tx
                .send(BackendMsg::HomeProjectConfirmFinished {
                    generation,
                    binding_id,
                    result,
                })
                .await;
        });
    }

    pub fn archive_session(&self, project_id: String, session_id: String) {
        let Some((client, connection)) = self.tagged_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionArchived {
                project_id,
                session_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let ui_tx = self.ui_tx.clone();
        let tx = self.scoped_tx(connection);
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let result = match client.archive_session(&session_id, false).await {
                Ok(response) => {
                    if rt_gen.load(Ordering::Acquire) == connection {
                        refresh_connection_snapshot(
                            &client,
                            &rt_slot,
                            &ui_tx,
                            Some((&rt_gen, connection)),
                        )
                        .await;
                    }
                    Ok(response.worktree)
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

    pub fn set_session_pinned(&self, session_id: String, pinned: bool, connection: u64, seq: u64) {
        let Some((client, active_connection)) = self.tagged_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionPinUpdated {
                session_id,
                connection,
                seq,
                pinned,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        if active_connection != connection {
            return;
        }
        let ui_tx = self.ui_tx.clone();
        let tx = self.scoped_tx(active_connection);
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let result = match client.set_session_pinned(&session_id, pinned).await {
                Ok(session) => {
                    if rt_gen.load(Ordering::Acquire) == active_connection {
                        refresh_connection_snapshot(
                            &client,
                            &rt_slot,
                            &ui_tx,
                            Some((&rt_gen, active_connection)),
                        )
                        .await;
                    }
                    Ok(session)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::SessionPinUpdated {
                    session_id,
                    connection,
                    seq,
                    pinned,
                    result,
                })
                .await;
        });
    }

    pub fn remove_project(&self, project_id: String, is_af_managed: bool) {
        self.remove_project_with_force(project_id, is_af_managed, false);
    }

    pub fn remove_project_with_force(
        &self,
        project_id: String,
        is_af_managed: bool,
        force_cleanup: bool,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::ProjectRemoved {
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            match execute_remove_project_with_options(
                &client,
                &project_id,
                is_af_managed,
                force_cleanup,
            )
            .await
            {
                Ok(()) => {
                    refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    let _ = tx
                        .send(BackendMsg::ProjectRemoved {
                            project_id,
                            result: Ok(()),
                        })
                        .await;
                }
                Err(ProjectRemoveFailure::Blocked(blocker)) => {
                    let _ = tx
                        .send(BackendMsg::ProjectRemoveBlocked {
                            project_id,
                            is_af_managed,
                            blocker,
                        })
                        .await;
                }
                Err(ProjectRemoveFailure::Message(msg)) => {
                    let _ = tx
                        .send(BackendMsg::ProjectRemoved {
                            project_id,
                            result: Err(msg),
                        })
                        .await;
                }
            }
        });
    }

    pub fn refresh_resumable_sessions(&self) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            if let Ok(sessions) = client.list_resumable_sessions().await {
                let _ = tx.send(BackendMsg::ResumableSessionsLoaded(sessions)).await;
            }
        });
    }

    pub fn resume_session_recovery(&self, session_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::SessionResumeRecoveryResult {
                    session_id,
                    result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let result = client
                .resume_session_recovery(&session_id)
                .await
                .map_err(|err| err.to_string());
            if result.is_ok() {
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                if let Ok(sessions) = client.list_resumable_sessions().await {
                    let _ = tx.send(BackendMsg::ResumableSessionsLoaded(sessions)).await;
                }
            }
            let _ = tx
                .send(BackendMsg::SessionResumeRecoveryResult { session_id, result })
                .await;
        });
    }

    pub fn invalidate_mcp_preview_cache(&self) {
        self.mcp_preview_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .invalidate_all();
    }

    pub fn refresh_mcp_preview(&self, project_id: Option<String>, bot_id: Option<String>) {
        let (client, expected_gen) = {
            let slot = self.client_slot.lock().expect("client");
            let Some(client) = slot.clone() else {
                return;
            };
            (client, self.connection_generation())
        };
        let key = (expected_gen, project_id.clone(), bot_id.clone());
        let mut epoch = match self
            .mcp_preview_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .begin(key.clone(), false, Instant::now())
        {
            McpPreviewFetchStart::Hit(servers) => {
                let _ = self.ui_tx.try_send(BackendMsg::McpPreviewLoaded {
                    project_id,
                    bot_id,
                    servers,
                });
                return;
            }
            McpPreviewFetchStart::Coalesced => return,
            McpPreviewFetchStart::Fetch { epoch } => epoch,
        };
        let tx = self.ui_tx.clone();
        let cache = self.mcp_preview_cache.clone();
        let rt_gen = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let mut retried = false;
            loop {
                let fetched = client
                    .preview_mcp_servers(project_id.as_deref(), bot_id.as_deref())
                    .await
                    .map(|r| r.servers)
                    .ok();
                let still_current = rt_gen.load(Ordering::Acquire) == expected_gen;
                let accept = cache.lock().unwrap_or_else(PoisonError::into_inner).finish(
                    epoch,
                    &key,
                    fetched.clone(),
                    still_current,
                    Instant::now(),
                );
                if accept {
                    let _ = tx
                        .send(BackendMsg::McpPreviewLoaded {
                            project_id,
                            bot_id,
                            servers: fetched.unwrap_or_default(),
                        })
                        .await;
                    break;
                }
                if !still_current || retried {
                    break;
                }
                retried = true;
                let next = cache.lock().unwrap_or_else(PoisonError::into_inner).begin(
                    key.clone(),
                    false,
                    Instant::now(),
                );
                match next {
                    McpPreviewFetchStart::Hit(servers) => {
                        let _ = tx
                            .send(BackendMsg::McpPreviewLoaded {
                                project_id,
                                bot_id,
                                servers,
                            })
                            .await;
                        break;
                    }
                    McpPreviewFetchStart::Coalesced => break,
                    McpPreviewFetchStart::Fetch { epoch: next_epoch } => {
                        epoch = next_epoch;
                    }
                }
            }
        });
    }

    pub fn start_session(&self, submit: NewSessionSubmit) {
        let Some(host_id) = self.active_host_id() else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionStarted(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        self.start_session_on_host(host_id, submit);
    }

    pub fn start_session_on_host(&self, host_id: HostId, submit: NewSessionSubmit) {
        let expected_gen = self.connection_generation();
        let is_active_host = self.active_host_id().as_ref() == Some(&host_id);
        let client =
            match self.prepare_host_dispatch(&host_id, HostCapabilityAction::InteractiveSession) {
                Ok(client) => client,
                Err(err) => {
                    if is_active_host {
                        let _ = self
                            .ui_tx
                            .try_send(BackendMsg::SessionStarted(Err(err.to_string())));
                    } else {
                        let _ = self.ui_tx.try_send(BackendMsg::HostSessionStarted {
                            host_id,
                            result: Err(err.to_string()),
                        });
                    }
                    return;
                }
            };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let rt_gen = self.realtime_gen.clone();
        let mode_slot = self.connection_mode_slot.clone();
        self.runtime.spawn(async move {
            let req = build_new_session_start_request(submit);
            let res = client
                .start_session(&req)
                .await
                .map_err(|e| format_start_session_error(&e));
            if is_active_host {
                let is_still_active = || {
                    rt_gen.load(Ordering::Acquire) == expected_gen
                        && mode_slot
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .as_ref()
                            .and_then(host_id_for_mode)
                            .as_ref()
                            == Some(&host_id)
                };
                if is_still_active() {
                    if matches!(
                        res,
                        Ok(StartSessionOutcome::Started { .. }
                            | StartSessionOutcome::Queued { .. }
                            | StartSessionOutcome::Joined { .. })
                    ) {
                        refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                    }
                    if is_still_active() {
                        let _ = tx.send(BackendMsg::SessionStarted(res)).await;
                    } else {
                        let _ = tx
                            .send(BackendMsg::HostSessionStarted {
                                host_id,
                                result: res,
                            })
                            .await;
                    }
                } else {
                    let _ = tx
                        .send(BackendMsg::HostSessionStarted {
                            host_id,
                            result: res,
                        })
                        .await;
                }
            } else {
                let _ = tx
                    .send(BackendMsg::HostSessionStarted {
                        host_id,
                        result: res,
                    })
                    .await;
            }
        });
    }

    pub fn load_starter_issues(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        connection: u64,
        project_id: String,
        request_seq: u64,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::SessionsStarterIssues,
        ) {
            return false;
        }
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::StarterIssuesLoaded {
                connection,
                project_id,
                request_seq,
                result: Err(desk_protocol::StarterIssuesApiError::offline(
                    "Nara 서버에 연결되지 않았습니다.",
                )),
            });
            return true;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_starter_issues(
                    &project_id,
                    Some(desk_protocol::DEFAULT_STARTER_ISSUES_LIMIT),
                )
                .await
                .map(Box::new)
                .map_err(|err| desk_protocol::StarterIssuesApiError::from_desk_error(&err));
            let _ = tx
                .send(BackendMsg::StarterIssuesLoaded {
                    connection,
                    project_id,
                    request_seq,
                    result: res,
                })
                .await;
        });
        true
    }

    pub fn revalidate_starter_issue(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        req: StarterIssueRevalidationRequest,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::SessionsStarterIssues,
        ) {
            return false;
        }
        let Some(client) = self.client_for_view(req.connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::StarterIssueRevalidated {
                connection: req.connection,
                project_id: req.project_id,
                number: req.number,
                for_send: req.for_send,
                request_seq: req.request_seq,
                result: Err(desk_protocol::StarterIssuesApiError::offline(
                    "Nara 서버에 연결되지 않았습니다.",
                )),
            });
            return true;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .revalidate_starter_issue(
                    &req.project_id,
                    req.number,
                    req.expected_repo.as_deref(),
                    req.for_send,
                )
                .await
                .map(Box::new)
                .map_err(|err| desk_protocol::StarterIssuesApiError::from_desk_error(&err));
            let _ = tx
                .send(BackendMsg::StarterIssueRevalidated {
                    connection: req.connection,
                    project_id: req.project_id,
                    number: req.number,
                    for_send: req.for_send,
                    request_seq: req.request_seq,
                    result: res,
                })
                .await;
        });
        true
    }

    pub fn update_session_model(
        &self,
        connection: u64,
        session_id: String,
        patch_gen: u64,
        request: UpdateSessionRequest,
        expected_idle_provider: Option<String>,
        registry: desk_protocol::ProviderRegistry,
    ) {
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::SessionModelPatchFailed {
                connection,
                session_id,
                patch_gen,
                message: "Nara 서버에 연결되지 않았습니다.".to_string(),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let updated = match patch_session_model(
                &client,
                &session_id,
                &request,
                expected_idle_provider.as_deref(),
                &registry,
            )
            .await
            {
                Ok(session) => session,
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::SessionModelPatchFailed {
                            connection,
                            session_id,
                            patch_gen,
                            message: err,
                        })
                        .await;
                    return;
                }
            };
            refresh_connection_snapshot(
                &client,
                &rt_slot,
                &tx,
                Some((&active_connection, connection)),
            )
            .await;
            let usage_result = client
                .get_usage_session(&session_id)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::StatusBarSessionUsageLoaded {
                    connection,
                    session_id: session_id.clone(),
                    conversation_id: None,
                    result: usage_result,
                })
                .await;
            let _ = tx
                .send(BackendMsg::SessionModelPatched {
                    connection,
                    session_id,
                    patch_gen,
                    provider: updated.provider,
                    model: updated.model,
                    effort: updated.effort,
                    service_tier: updated.service_tier,
                    account_id: updated.account_id,
                    idle: updated.status == SessionStatus::Idle,
                })
                .await;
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

    pub fn schedule_pending_model_poll(&self) {
        if PENDING_MODEL_POLL_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let client_slot = self.client_slot.clone();
        let rt_slot = self.realtime_slot.clone();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            for _ in 0..10 {
                tokio::time::sleep(Duration::from_millis(1200)).await;
                if tx.is_closed() {
                    break;
                }
                let Some(client) = client_slot.lock().expect("client").clone() else {
                    break;
                };
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
                let still_pending = rt_slot
                    .lock()
                    .expect("realtime slot")
                    .as_ref()
                    .and_then(|h| h.state().borrow().snapshot.clone())
                    .is_some_and(|snap| {
                        snap.runner.providers.iter().any(|p| {
                            p.capabilities
                                .get("discoveryStatus")
                                .and_then(|v| v.as_str())
                                == Some("pending")
                        })
                    });
                if !still_pending {
                    break;
                }
            }
            PENDING_MODEL_POLL_ACTIVE.store(false, Ordering::Release);
        });
    }

    pub fn refresh_provider_accounts(&self) {
        let generation = self.connection_generation();
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.accounts)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_provider_accounts()
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountsLoaded(generation, request, res))
                .await;
        });
    }

    pub fn refresh_usage_limits(&self) {
        let generation = self.connection_generation();
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.limits)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_usage_limits().await.map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::UsageLimitsLoaded(generation, request, res))
                .await;
        });
    }

    pub fn refresh_all_provider_usage(
        &self,
        generation: u64,
        registry: desk_protocol::ProviderRegistry,
    ) -> bool {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.refresh)
        else {
            return false;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .probe_all_provider_accounts(&registry)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::UsageRefreshFinished(
                    generation, request, result,
                ))
                .await;
        });
        true
    }

    pub fn create_provider_account(&self, generation: u64, req: CreateProviderAccountRequest) {
        let Some(client) = self.client_for_view(generation) else {
            let _ = self.ui_tx.try_send(BackendMsg::ProviderAccountCreated(
                generation,
                Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            ));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            match client.create_provider_account(&req).await {
                Ok(_) => {
                    let _ = tx
                        .send(BackendMsg::ProviderAccountCreated(generation, Ok(())))
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ProviderAccountCreated(
                            generation,
                            Err(err.to_string()),
                        ))
                        .await;
                }
            }
        });
    }

    pub fn toggle_provider_account(&self, generation: u64, account_id: String, enabled: bool) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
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
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn reorder_provider_accounts(&self, generation: u64, account_ids: Vec<String>) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .reorder_provider_accounts(&account_ids)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn delete_provider_account(&self, generation: u64, account_id: String) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .delete_provider_account(&account_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn fetch_provider_account_impact(
        &self,
        generation: u64,
        account_id: String,
        mode: crate::provider_accounts_view::AccountImpactActionMode,
    ) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        let _ = tx.try_send(BackendMsg::ProviderAccountImpactStarted(
            generation,
            request,
            account_id.clone(),
            mode,
        ));
        self.runtime.spawn(async move {
            let res = client
                .get_provider_account_impact(&account_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountImpactLoaded(
                    generation, request, account_id, mode, res,
                ))
                .await;
        });
    }

    pub fn confirm_account_impact_action(
        &self,
        generation: u64,
        account_id: String,
        mode: crate::provider_accounts_view::AccountImpactActionMode,
        expected_impact: desk_protocol::ProviderAccountImpactResponse,
    ) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        let _ = tx.try_send(BackendMsg::ProviderAccountImpactSubmitting(
            generation,
            request,
            account_id.clone(),
            mode,
        ));
        self.runtime.spawn(async move {
            let fresh = match client.get_provider_account_impact(&account_id).await {
                Ok(impact) => impact,
                Err(err) => {
                    let msg = err.to_string();
                    let _ = tx
                        .send(BackendMsg::ProviderAccountImpactLoaded(
                            generation,
                            request,
                            account_id,
                            mode,
                            Err(msg),
                        ))
                        .await;
                    return;
                }
            };
            let busy =
                fresh.blocking_work.running_turns > 0 || fresh.blocking_work.pending_approvals > 0;
            let unsupported = (mode
                == crate::provider_accounts_view::AccountImpactActionMode::Logout
                && !fresh.capabilities.individual_logout_supported)
                || (mode == crate::provider_accounts_view::AccountImpactActionMode::Disconnect
                    && !fresh.capabilities.disconnect_supported);
            if busy
                || unsupported
                || crate::provider_accounts_view::impact_snapshot_changed(&expected_impact, &fresh)
            {
                let _ = tx
                    .send(BackendMsg::ProviderAccountImpactLoaded(
                        generation,
                        request,
                        account_id,
                        mode,
                        Ok(fresh),
                    ))
                    .await;
                let notice = if unsupported {
                    match mode {
                        crate::provider_accounts_view::AccountImpactActionMode::Logout => {
                            "이 서비스는 공식 개별 로그아웃을 지원하지 않습니다.".to_string()
                        }
                        crate::provider_accounts_view::AccountImpactActionMode::Disconnect => {
                            "이 계정은 앱 연결 해제를 지원하지 않습니다.".to_string()
                        }
                    }
                } else if busy {
                    "실행 중인 작업이나 승인 대기가 있어 중단했습니다. 완료 후 다시 시도하세요."
                        .to_string()
                } else {
                    "영향 범위가 바뀌었습니다. 최신 영향 내역을 확인한 뒤 다시 눌러 주세요."
                        .to_string()
                };
                let _ = tx
                    .send(BackendMsg::ProviderAccountActionResult(
                        generation,
                        request,
                        Err(notice),
                    ))
                    .await;
                return;
            }
            let res = match mode {
                crate::provider_accounts_view::AccountImpactActionMode::Logout => client
                    .logout_provider_account(&account_id)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                crate::provider_accounts_view::AccountImpactActionMode::Disconnect => client
                    .delete_provider_account(&account_id)
                    .await
                    .map_err(|e| e.to_string()),
            };
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn set_project_default_account(
        &self,
        generation: u64,
        project_id: String,
        provider_kind: String,
        account_id: Option<String>,
    ) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let mut map = std::collections::BTreeMap::new();
            map.insert(provider_kind, account_id);
            let res = client
                .set_project_default_accounts(&project_id, &map)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn rename_provider_account_alias(
        &self,
        generation: u64,
        account_id: String,
        alias: Option<String>,
    ) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let req = UpdateProviderAccountRequest {
                label: alias.clone(),
                display_alias: Some(alias),
                ..Default::default()
            };
            let res = client
                .update_provider_account(&account_id, &req)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn probe_provider_account(&self, generation: u64, account_id: String) -> bool {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return false;
        };
        let tx = self.ui_tx.clone();
        let _ = tx.try_send(BackendMsg::ProviderAccountProbeStarted(
            generation,
            request,
            account_id.clone(),
        ));
        self.runtime.spawn(async move {
            let res = client
                .probe_provider_account_manual(&account_id)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
        true
    }

    #[cfg(feature = "test-support")]
    pub fn login_command_request_count(&self) -> u64 {
        self.quota_requests.login.load(Ordering::Acquire)
    }

    pub fn fetch_account_login_command(&self, generation: u64, account_id: String) -> Option<u64> {
        let (request, client) = self.quota_request(generation, &self.quota_requests.login)?;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .account_login_command(&account_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AccountLoginCommandLoaded(
                    generation, request, res,
                ))
                .await;
        });
        Some(request)
    }

    pub fn dismiss_account_login_command(&self, generation: u64) {
        if let Some((request, _)) = self.quota_request(generation, &self.quota_requests.login) {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::DismissAccountLoginCommand(generation, request));
        }
    }

    pub fn fetch_setup_status(&self, generation: u64, refresh: bool) -> bool {
        self.fetch_setup_status_request(generation, refresh)
            .is_some()
    }

    pub fn fetch_setup_status_request(&self, generation: u64, refresh: bool) -> Option<u64> {
        let (request, client) = self.quota_request(generation, &self.quota_requests.setup)?;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_scoped_setup_status(refresh)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SetupStatusLoaded(generation, request, res))
                .await;
        });
        Some(request)
    }

    pub fn complete_setup(
        &self,
        generation: u64,
        recovery: Option<&crate::setup_recovery::Store>,
        start: bool,
    ) -> Result<(), &'static str> {
        self.complete_setup_with_pause(
            generation,
            recovery,
            start,
            crate::setup_recovery::lock_pause,
        )
    }

    pub(crate) fn complete_setup_with_pause(
        &self,
        generation: u64,
        recovery: Option<&crate::setup_recovery::Store>,
        start: bool,
        pause: impl FnMut(),
    ) -> Result<(), &'static str> {
        if self.client_for_view(generation).is_none() {
            return Err("연결을 확인한 뒤 다시 시도하세요.");
        }
        let reserved = crate::setup_recovery::reserve_with(
            recovery,
            start,
            crate::setup_recovery::BUSY,
            crate::setup_recovery::RECORD_ERROR,
            pause,
            |pending| {
                let epoch = &self.quota_requests.setup_save;
                self.quota_request_with(
                    generation,
                    epoch,
                    "연결을 확인한 뒤 다시 시도하세요.",
                    || pending.commit(),
                )
            },
        );
        let (request, client, attempt) = match reserved {
            Ok(reserved) => reserved,
            Err(err) => {
                if (err == crate::setup_recovery::BUSY
                    || err == crate::setup_recovery::RECORD_ERROR)
                    && self.client_for_view(generation).is_none()
                {
                    return Err("연결을 확인한 뒤 다시 시도하세요.");
                }
                return Err(err);
            }
        };
        let dispatch = crate::setup_recovery::Dispatch::new(recovery, attempt);
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.complete_scoped_setup(dispatch.scope()).await;
            let _ = tx
                .send(BackendMsg::SetupCompleted(
                    generation, request, dispatch, res,
                ))
                .await;
        });
        Ok(())
    }

    pub fn fetch_setup_login_command(
        &self,
        generation: u64,
        tool: String,
        fallback_command: String,
    ) {
        let Some((_, client)) = self.quota_request(generation, &self.quota_requests.login) else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .setup_login_command(&tool)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SetupLoginCommandLoaded {
                    generation,
                    tool,
                    fallback_command,
                    result: res,
                })
                .await;
        });
    }

    pub fn save_af_workflow_model_defaults(
        &self,
        generation: u64,
        keys: Vec<String>,
        default: Option<AfWorkflowModelDefault>,
        apply_all: bool,
        patch: serde_json::Value,
    ) {
        let Some((client, _request, mut turn)) = self.ordered_settings_client(generation, None)
        else {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::AfWorkflowModelDefaultsPatched {
                    connection: generation,
                    keys,
                    default,
                    apply_all,
                    result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .patch_settings(&patch)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            if res.is_ok() {
                refresh_connection_snapshot(
                    &client,
                    &rt_slot,
                    &tx,
                    Some((&active_connection, generation)),
                )
                .await;
            }
            let _ = tx
                .send(BackendMsg::AfWorkflowModelDefaultsPatched {
                    connection: generation,
                    keys,
                    default,
                    apply_all,
                    result: res,
                })
                .await;
        });
    }

    pub fn set_provider_enabled(&self, generation: u64, provider_id: String, enabled: bool) {
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.action)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let res = client
                .set_provider_enabled(&provider_id, enabled)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            if res.is_ok() {
                refresh_connection_snapshot(
                    &client,
                    &rt_slot,
                    &tx,
                    Some((&active_connection, generation)),
                )
                .await;
            }
            let _ = tx
                .send(BackendMsg::ProviderAccountActionResult(
                    generation, request, res,
                ))
                .await;
        });
    }

    pub fn load_provider_cli_updates(&self, generation: u64, provider_ids: Vec<String>) {
        for provider_id in provider_ids {
            self.load_provider_cli_update_with_clear(generation, provider_id, false);
        }
    }

    pub fn reload_provider_cli_update(&self, generation: u64, provider_id: String) {
        self.load_provider_cli_update_with_clear(generation, provider_id, true);
    }

    fn load_provider_cli_update_with_clear(
        &self,
        generation: u64,
        provider_id: String,
        clear_error: bool,
    ) {
        let Some(client) = self.client_for_view(generation) else {
            return;
        };
        let tx = self.ui_tx.clone();
        let active_gen = self.realtime_gen.clone();
        let active_pollers = self.active_cli_update_pollers.clone();
        self.runtime.spawn(async move {
            let result = client
                .get_provider_cli_update(&provider_id)
                .await
                .map_err(|e| desk_protocol::format_provider_cli_update_error(&e));
            let should_poll = matches!(
                &result,
                Ok(status) if status.state == desk_protocol::ProviderCliUpdateState::Updating
            );
            let _ = tx
                .send(BackendMsg::ProviderCliUpdateLoaded {
                    generation,
                    provider_id: provider_id.clone(),
                    result,
                    clear_error,
                })
                .await;
            if should_poll {
                Self::poll_provider_cli_update_if_needed(
                    client,
                    tx,
                    active_gen,
                    active_pollers,
                    generation,
                    provider_id,
                )
                .await;
            }
        });
    }

    pub fn trigger_provider_cli_update(&self, generation: u64, provider_id: String) {
        let Some(client) = self.client_for_view(generation) else {
            return;
        };
        let Some(trigger_guard) = CliUpdatePollerGuard::try_acquire(
            self.active_cli_update_triggers.clone(),
            generation,
            provider_id.clone(),
        ) else {
            return;
        };
        let _ = self
            .ui_tx
            .try_send(BackendMsg::ProviderCliUpdateTriggering {
                generation,
                provider_id: provider_id.clone(),
            });
        let tx = self.ui_tx.clone();
        let active_gen = self.realtime_gen.clone();
        let active_pollers = self.active_cli_update_pollers.clone();
        self.runtime.spawn(async move {
            let _trigger_guard = trigger_guard;
            let result = client
                .trigger_provider_cli_update(&provider_id)
                .await
                .map_err(|e| desk_protocol::format_provider_cli_update_error(&e));
            let should_poll = matches!(
                &result,
                Ok(status) if status.state == desk_protocol::ProviderCliUpdateState::Updating
            );
            let _ = tx
                .send(BackendMsg::ProviderCliUpdateLoaded {
                    generation,
                    provider_id: provider_id.clone(),
                    result,
                    clear_error: true,
                })
                .await;
            if should_poll {
                Self::poll_provider_cli_update_if_needed(
                    client,
                    tx,
                    active_gen,
                    active_pollers,
                    generation,
                    provider_id,
                )
                .await;
            }
        });
    }

    pub fn set_provider_cli_auto_update(
        &self,
        generation: u64,
        provider_id: String,
        enabled: bool,
    ) {
        let Some(client) = self.client_for_view(generation) else {
            return;
        };
        let Some(save_guard) = CliUpdatePollerGuard::try_acquire(
            self.active_cli_auto_update_saves.clone(),
            generation,
            provider_id.clone(),
        ) else {
            return;
        };
        let _ = self
            .ui_tx
            .try_send(BackendMsg::ProviderCliAutoUpdateSaving {
                generation,
                provider_id: provider_id.clone(),
            });
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let _save_guard = save_guard;
            let result = client
                .set_provider_cli_auto_update(&provider_id, enabled)
                .await
                .map_err(|e| desk_protocol::format_provider_cli_update_error(&e));
            let _ = tx
                .send(BackendMsg::ProviderCliAutoUpdateSaved {
                    generation,
                    provider_id,
                    result,
                })
                .await;
        });
    }

    async fn poll_provider_cli_update_if_needed(
        client: DeskClient,
        tx: async_channel::Sender<BackendMsg>,
        active_gen: Arc<AtomicU64>,
        active_pollers: Arc<Mutex<std::collections::HashSet<(u64, String)>>>,
        generation: u64,
        provider_id: String,
    ) {
        let Some(_guard) =
            CliUpdatePollerGuard::try_acquire(active_pollers, generation, provider_id.clone())
        else {
            return;
        };
        for _ in 0..900 {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            if active_gen.load(Ordering::Acquire) != generation {
                break;
            }
            match client.get_provider_cli_update(&provider_id).await {
                Ok(status) => {
                    let still_updating =
                        status.state == desk_protocol::ProviderCliUpdateState::Updating;
                    let _ = tx
                        .send(BackendMsg::ProviderCliUpdateLoaded {
                            generation,
                            provider_id: provider_id.clone(),
                            result: Ok(status),
                            clear_error: false,
                        })
                        .await;
                    if !still_updating {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ProviderCliUpdateLoaded {
                            generation,
                            provider_id,
                            result: Err(desk_protocol::format_provider_cli_update_error(&err)),
                            clear_error: false,
                        })
                        .await;
                    break;
                }
            }
        }
    }

    pub fn reinstall_af_root(
        &self,
        generation: u64,
        provider_id: String,
        root: String,
        provider_ids: Vec<String>,
    ) {
        let Some(client) = self.client_for_view(generation) else {
            return;
        };
        let _ = self
            .ui_tx
            .try_send(BackendMsg::ProviderCliReinstallStarted {
                generation,
                root: root.clone(),
            });
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = client
                .reinstall_af_root(&root)
                .await
                .map_err(|e| desk_protocol::format_provider_cli_update_error(&e));
            if result.is_ok() {
                for pid in resolve_reinstall_refresh_providers(&provider_id, &provider_ids) {
                    if let Ok(updated) = client.get_provider_cli_update(&pid).await {
                        let _ = tx
                            .send(BackendMsg::ProviderCliUpdateLoaded {
                                generation,
                                provider_id: pid.clone(),
                                result: Ok(updated),
                                clear_error: pid == provider_id,
                            })
                            .await;
                    }
                }
            }
            let _ = tx
                .send(BackendMsg::ProviderCliReinstallResult {
                    generation,
                    provider_id,
                    root,
                    result,
                })
                .await;
        });
    }

    pub fn refresh_provider_models(&self, provider_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = client
                .refresh_provider_models(&provider_id)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            if let Err(err) = res {
                let _ = tx.send(BackendMsg::StateError(err)).await;
            }
        });
    }

    #[cfg(test)]
    pub fn refresh_factory_settings(&self) {
        let connection = self.connection_generation();
        let Some((client, request, mut turn)) =
            self.ordered_settings_client(connection, Some(&self.factory_settings_gen))
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .get_factory_settings()
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::FactorySettingsLoaded {
                    connection,
                    request,
                    result: res,
                })
                .await;
        });
    }

    pub fn update_factory_settings(
        &self,
        connection: u64,
        enabled: Option<bool>,
        lessons_auto_inject: Option<bool>,
    ) -> bool {
        let Some((client, request, mut turn)) =
            self.ordered_settings_client(connection, Some(&self.factory_settings_gen))
        else {
            return false;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .patch_factory_settings(enabled, lessons_auto_inject)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::FactorySettingsLoaded {
                    connection,
                    request,
                    result: res,
                })
                .await;
        });
        true
    }

    pub fn update_self_improvement_settings(
        &self,
        connection: u64,
        enabled: Option<bool>,
        capture_review_lessons: Option<bool>,
    ) -> bool {
        let Some((client, request, mut turn)) =
            self.ordered_settings_client(connection, Some(&self.self_improvement_settings_gen))
        else {
            return false;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .update_self_improvement_settings(enabled, capture_review_lessons)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SelfImprovementSettingsLoaded {
                    connection,
                    request,
                    result: res,
                })
                .await;
        });
        true
    }

    pub fn refresh_self_improvement_project(&self, project_id: String) {
        let connection = self.connection_generation();
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let request = self
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_self_improvement_state(&project_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SelfImprovementProjectLoaded {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn refresh_self_improvement_proposals(&self, connection: u64, project_id: String) {
        if self.connection_generation() != connection {
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let request = self
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .refresh_self_improvement_with_mode(&project_id, "auto")
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SelfImprovementProjectLoaded {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn dismiss_self_improvement_proposal(
        &self,
        connection: u64,
        project_id: String,
        proposal_id: String,
    ) {
        if self.connection_generation() != connection {
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let request = self
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client
                .dismiss_self_improvement_proposal(&project_id, &proposal_id)
                .await
            {
                Ok(_) => client
                    .get_self_improvement_state(&project_id)
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx
                .send(BackendMsg::SelfImprovementProjectLoaded {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn export_self_improvement_proposal(
        &self,
        connection: u64,
        project_id: String,
        proposal_id: String,
    ) {
        if self.connection_generation() != connection {
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let request = self
            .self_improvement_export_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .export_self_improvement_proposal(&project_id, &proposal_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SelfImprovementDraftExported {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn forget_self_improvement_lesson(
        &self,
        connection: u64,
        project_id: String,
        lesson_id: String,
    ) {
        if self.connection_generation() != connection {
            return;
        }
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let request = self
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client
                .delete_self_improvement_lesson(&project_id, &lesson_id)
                .await
            {
                Ok(_) => client
                    .get_self_improvement_state(&project_id)
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx
                .send(BackendMsg::SelfImprovementProjectLoaded {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn refresh_settings_document(&self) {
        let connection = self.connection_generation();
        let Some((client, factory_request, self_improvement_request, mut turn)) =
            self.ordered_settings_document_client(connection)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .get_settings_document()
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::SettingsDocumentLoaded {
                    connection,
                    from_patch: false,
                    lang_seq: None,
                    factory_request,
                    self_improvement_request,
                    result: res,
                })
                .await;
        });
    }

    pub fn patch_settings_document(&self, connection: u64, patch: serde_json::Value) {
        self.patch_settings_document_with_lang_seq(connection, patch, None);
    }

    pub fn patch_settings_document_with_lang_seq(
        &self,
        connection: u64,
        patch: serde_json::Value,
        lang_seq: Option<u64>,
    ) {
        let Some((client, _, mut turn)) = self.ordered_settings_client(connection, None) else {
            let _ = self.ui_tx.try_send(BackendMsg::SettingsDocumentLoaded {
                connection,
                from_patch: true,
                lang_seq,
                factory_request: 0,
                self_improvement_request: 0,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            turn.wait().await;
            let res = client
                .patch_settings_document(&patch)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            if res.is_ok() {
                refresh_connection_snapshot(
                    &client,
                    &rt_slot,
                    &tx,
                    Some((&active_connection, connection)),
                )
                .await;
            }
            let _ = tx
                .send(BackendMsg::SettingsDocumentLoaded {
                    connection,
                    from_patch: true,
                    lang_seq,
                    factory_request: 0,
                    self_improvement_request: 0,
                    result: res,
                })
                .await;
        });
    }

    pub fn patch_project_settings(&self, project_id: String, patch: ProjectSettingsPatch) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::ProjectSettingsPatched(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = client
                .patch_project_settings(&project_id, &patch)
                .await
                .map_err(|e| e.to_string());
            if res.is_ok() {
                refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            }
            let _ = tx.send(BackendMsg::ProjectSettingsPatched(res)).await;
        });
    }

    pub fn refresh_secrets(&self) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.list_secrets().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::SecretsLoaded(res)).await;
        });
    }

    pub fn put_secret(&self, key: String, value: String) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::SecretActionDone(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.put_secret(&key, &value).await {
                Ok(_) => {
                    if let Ok(list) = client.list_secrets().await {
                        let _ = tx.send(BackendMsg::SecretsLoaded(Ok(list))).await;
                    }
                    Ok(format!("시크릿 '{key}' 저장됨"))
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::SecretActionDone(res)).await;
        });
    }

    pub fn delete_secret(&self, key: String) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::SecretActionDone(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.delete_secret(&key).await {
                Ok(_) => {
                    if let Ok(list) = client.list_secrets().await {
                        let _ = tx.send(BackendMsg::SecretsLoaded(Ok(list))).await;
                    }
                    Ok(format!("시크릿 '{key}' 삭제됨"))
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::SecretActionDone(res)).await;
        });
    }

    pub(crate) fn factory_connection(&self) -> Option<u64> {
        self.client_slot
            .lock()
            .expect("client slot")
            .as_ref()
            .map(|_| self.connection_generation())
    }

    pub(crate) fn request_factory_control(
        &self,
        request: crate::ui_components::factory_stop::FactoryRequest,
    ) -> bool {
        use crate::ui_components::factory_stop::FactoryCommand;
        let Some(client) = self.client_for_view(request.connection) else {
            return false;
        };
        let tx = self.ui_tx.clone();
        let generation = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            let current = || generation.load(Ordering::Acquire) == request.connection;
            if !current() {
                return;
            }
            let result = match request.command {
                FactoryCommand::Read => client.get_global_kill_switch().await,
                FactoryCommand::Stop => client.stop_global_factory().await,
                FactoryCommand::Resume(revision) => {
                    match client.resume_global_factory(revision).await {
                        Err(DeskError::HttpStatus { status: 409, .. }) if current() => {
                            client.get_global_kill_switch().await
                        }
                        other => other,
                    }
                }
            };
            let _ = tx
                .send(BackendMsg::KillSwitchUpdated {
                    request,
                    response: result.ok(),
                })
                .await;
        });
        true
    }

    pub fn refresh_snapshot(&self) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let rt_slot = self.realtime_slot.clone();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
        });
    }

    pub fn refresh_connection_snapshot(&self, connection: u64) {
        let Some(client) = self.client_for_view(connection) else {
            return;
        };
        let rt_slot = self.realtime_slot.clone();
        let tx = self.ui_tx.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            refresh_connection_snapshot(
                &client,
                &rt_slot,
                &tx,
                Some((&active_connection, connection)),
            )
            .await;
        });
    }

    pub fn refresh_resolved_inbox(&self) {
        let Some((client, generation)) = self.tagged_client() else {
            return;
        };
        let request_seq = self.resolved_inbox_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            refresh_resolved_inbox_and_emit(&client, generation, request_seq, &tx).await;
        });
    }

    pub fn refresh_af_state(&self) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_af_state().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::AfStateLoaded(res)).await;
        });
    }

    pub fn refresh_computer_status(&self) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::ComputerStatusLoaded(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_computer_status()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ComputerStatusLoaded(res)).await;
        });
    }

    pub fn set_bot_computer_takeover(&self, bot_id: String, mode: String) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotComputerActionDone(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.set_bot_computer_takeover(&bot_id, &mode).await {
                Ok(_) => {
                    if let Ok(status) = client.get_computer_status().await {
                        let _ = tx.send(BackendMsg::ComputerStatusLoaded(Ok(status))).await;
                    }
                    let msg = match mode.as_str() {
                        "user_takeover" => "직접 제어로 전환했습니다.",
                        "release_to_bot" => "봇에게 컴퓨터 제어를 돌려주었습니다.",
                        "stop" => "컴퓨터 제어를 중단했습니다.",
                        _ => "컴퓨터 제어 상태를 업데이트했습니다.",
                    };
                    Ok(msg.to_string())
                }
                Err(_) => Err("컴퓨터 제어 상태를 바꾸지 못했습니다.".to_string()),
            };
            let _ = tx.send(BackendMsg::BotComputerActionDone(res)).await;
        });
    }

    pub fn stop_bot_computer(&self, bot_id: String) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotComputerActionDone(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.stop_bot_computer(&bot_id).await {
                Ok(_) => {
                    if let Ok(status) = client.get_computer_status().await {
                        let _ = tx.send(BackendMsg::ComputerStatusLoaded(Ok(status))).await;
                    }
                    Ok("컴퓨터 제어를 즉시 중단했습니다.".to_string())
                }
                Err(_) => Err("컴퓨터 제어 중단에 실패했습니다.".to_string()),
            };
            let _ = tx.send(BackendMsg::BotComputerActionDone(res)).await;
        });
    }

    pub fn sync_bot_computer_stream(&self, target_bot_id: Option<String>) {
        let target_bot = target_bot_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        let client_opt = self.current_desk_client();
        let conn_gen = self.realtime_gen.load(Ordering::Acquire);

        let mut guard = self
            .computer_stream_slot
            .lock()
            .expect("computer stream slot");

        let should_keep = match (&target_bot, client_opt.as_ref(), guard.as_ref()) {
            (Some(want_id), Some(_), Some((cur_id, cur_gen, handle))) => {
                cur_id == want_id && *cur_gen == conn_gen && !handle.is_finished()
            }
            (None, _, None) => true,
            _ => false,
        };
        if should_keep {
            return;
        }

        if let Some((_, _, old_handle)) = guard.take() {
            old_handle.abort();
        }

        let (Some(bot_id), Some(client)) = (target_bot, client_opt) else {
            return;
        };

        let tx = self.ui_tx.clone();
        let generation = self.realtime_gen.clone();
        let stream_bot = bot_id.clone();
        let shutdown_rx = self.shutdown_tx.subscribe();
        let reset_rx = self.manual_reset_tx.subscribe();
        let handle = self.runtime.spawn(async move {
            run_bot_computer_stream_loop(BotComputerStreamLoop {
                client,
                stream_bot,
                conn_gen,
                generation,
                tx,
                initial_backoff: RECONNECT_BACKOFF_INITIAL,
                max_backoff: RECONNECT_BACKOFF_MAX,
                shutdown_rx,
                reset_rx,
            })
            .await;
        });
        *guard = Some((bot_id, conn_gen, handle));
    }

    pub fn refresh_updates(&self, refresh: bool) {
        self.refresh_updates_with_seq(refresh, 0);
    }

    pub fn refresh_updates_with_seq(&self, refresh: bool, seq: u64) {
        let connection = self.connection_generation();
        let tx = self.ui_tx.clone();
        let Some(client) = self.current_desk_client() else {
            let _ = tx.try_send(BackendMsg::UpdatesStatusLoadedWithSeq {
                connection,
                seq,
                result: Err("서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client.get_updates(refresh).await.map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::UpdatesStatusLoadedWithSeq {
                    connection,
                    seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn fetch_update_notes(&self, version: Option<String>) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_update_notes(version.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::UpdateNotesLoaded(res)).await;
        });
    }

    pub fn refresh_image_engines(&self, project_id: Option<String>) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_image_engines(project_id.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ImageEnginesLoaded(res)).await;
        });
    }

    pub fn test_image_generation(&self, project_id: Option<String>) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::ImageTestDone(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .test_image_generation(project_id.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::ImageTestDone(res)).await;
        });
    }

    pub fn refresh_voice_inventory(&self) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let local_res = client
                .get_local_voice_status()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::VoiceLocalLoaded(local_res)).await;
            let voices_res = client.get_voices().await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::VoicesLoaded(voices_res)).await;
        });
    }

    pub fn refresh_github_connection(&self) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_github_connection()
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::GitHubConnectionLoaded(res)).await;
        });
    }

    pub fn set_network_password(&self, password: String) {
        if let Err(msg) = desk_protocol::validate_network_password(&password) {
            let _ = self
                .ui_tx
                .try_send(BackendMsg::NetworkPasswordUpdated(Err(msg.to_string())));
            return;
        }
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkPasswordUpdated(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .set_network_password(&SetNetworkPasswordRequest::Password { password })
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::NetworkPasswordUpdated(res)).await;
        });
    }

    pub fn set_network_enabled(&self, enabled: bool) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkSettingsUpdated(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .set_network_enabled(enabled)
                .await
                .map(|status| desk_protocol::NetworkSettingsResponse {
                    enabled: status.enabled,
                    port: status.port,
                    has_password: status.password_set,
                    bind_host: None,
                    mode: Some(
                        if status.enabled {
                            "network"
                        } else {
                            "loopback"
                        }
                        .to_string(),
                    ),
                    devices: status
                        .devices
                        .into_iter()
                        .filter_map(|d| serde_json::to_value(d).ok())
                        .collect(),
                    tailscale: None,
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::NetworkSettingsUpdated(res)).await;
        });
    }

    pub fn update_network_settings(&self, req: NetworkPutRequest) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkSettingsUpdated(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .update_network_settings(&req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::NetworkSettingsUpdated(res)).await;
        });
    }

    pub fn refresh_provider_models_detail(&self, provider_id: String) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        self.runtime.spawn(async move {
            let res = client
                .refresh_provider_models_detail(&provider_id)
                .await
                .map_err(|e| e.to_string());
            refresh_snapshot_and_emit(&client, &rt_slot, &tx).await;
            let _ = tx.send(BackendMsg::ProviderModelsRefreshed(res)).await;
        });
    }

    pub fn set_bot_conversation_id(&self, bot_id: &str, conversation_id: Option<String>) {
        if let Ok(mut map) = self.active_bot_conversations.lock() {
            match conversation_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(cid) => {
                    map.insert(bot_id.to_string(), cid.to_string());
                }
                None => {
                    map.remove(bot_id);
                }
            }
        }
    }

    fn active_bot_conversation(&self, bot_id: &str) -> Option<String> {
        lookup_bot_conversation(&self.active_bot_conversations, bot_id)
    }

    pub fn refresh_bots(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            if let Err(err) =
                fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx).await
            {
                let _ = tx.send(BackendMsg::BotsError(Some(err))).await;
            }
        });
    }

    pub fn refresh_bots_summary(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            if let Err(err) = fetch_and_emit_bots_summary(&client, &tx).await {
                let _ = tx.send(BackendMsg::BotsError(Some(err))).await;
            }
        });
    }

    pub fn refresh_bot_approvals(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            if let Ok(cards) = client.list_bot_approvals().await {
                let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
            }
        });
    }

    pub fn create_bot(&self, req: CreateBotRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotCreated(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            match client.create_bot(&req).await {
                Ok(created) => {
                    let created_at = Instant::now();
                    *active_bot_slot.lock().expect("active bot slot") =
                        Some(created.bot_id.clone());
                    let bot_id = created.bot_id.clone();
                    let created_conv = created.conversation_id.clone();
                    let _ = tx
                        .send(BackendMsg::BotCreated(Ok((Box::new(created), created_at))))
                        .await;
                    if fetch_and_emit_bots(
                        &client,
                        &active_bot_slot,
                        &active_bot_conversations,
                        &tx,
                    )
                    .await
                    .is_err()
                    {
                        let _ = fetch_and_emit_bot_scope(
                            &client,
                            &bot_id,
                            created_conv.as_deref(),
                            &tx,
                        )
                        .await;
                    }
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
                "Nara 서버에 연결되지 않았습니다.".to_string(),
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

    pub fn load_bot_role_packs(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotRolePacksLoaded(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .list_bot_role_packs(None)
                .await
                .map_err(|err| err.to_string());
            let _ = tx.send(BackendMsg::BotRolePacksLoaded(res)).await;
        });
    }

    pub fn current_connection_cycle(&self) -> Option<u64> {
        self.client_slot
            .lock()
            .expect("client")
            .as_ref()
            .map(|c| c.gate().connection_cycle())
    }

    pub fn invalidate_bot_create_options(&self) {
        self.create_options_req_seq.fetch_add(1, Ordering::AcqRel);
    }

    pub fn load_bot_create_options(&self) -> (u64, Option<u64>) {
        let request_seq = self.create_options_req_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotCreateOptionsLoaded {
                request_seq,
                connection_cycle: 0,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return (request_seq, Some(0));
        };
        let connection_cycle = client.gate().connection_cycle();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_bot_create_options()
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotCreateOptionsLoaded {
                    request_seq,
                    connection_cycle,
                    result: res,
                })
                .await;
        });
        (request_seq, Some(connection_cycle))
    }

    pub fn preview_bot_template(&self, template_id: String, pack_version: u32) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::BotImportPreviewReady(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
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
                "Nara 서버에 연결되지 않았습니다.".to_string(),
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
                "Nara 서버에 연결되지 않았습니다.".to_string(),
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

    pub fn create_pack_install_approval(
        &self,
        preview: InstallIntentPreview,
        policy_epoch: u64,
        capabilities: Option<desk_protocol::Capabilities>,
    ) {
        let (client, tx) = self.scoped_client();
        let intent_id = preview.intent_id.clone();
        let preview_sha256 = preview.preview_sha256.clone();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotImportApprovalCreated {
                intent_id,
                preview_sha256,
                policy_epoch,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        if !desk_protocol::is_capability_available(
            capabilities.as_ref(),
            desk_protocol::CapabilityId::BotsTemplates,
        ) {
            let _ = tx.try_send(BackendMsg::BotImportApprovalCreated {
                intent_id,
                preview_sha256,
                policy_epoch,
                result: Err("봇 설치 승인 기능을 사용할 수 없습니다.".to_string()),
            });
            return;
        }
        if let Err(err) = preview.validate_forced_t1() {
            let _ = tx.try_send(BackendMsg::BotImportApprovalCreated {
                intent_id,
                preview_sha256,
                policy_epoch,
                result: Err(err.to_string()),
            });
            return;
        }
        self.runtime.spawn(async move {
            let res = client
                .create_pack_install_approval(&desk_protocol::CreateInstallApprovalRequest {
                    intent_id: intent_id.clone(),
                    payload_sha256: preview_sha256.clone(),
                    policy_epoch: Some(policy_epoch),
                })
                .await
                .map(|resp| resp.approval)
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotImportApprovalCreated {
                    intent_id,
                    preview_sha256,
                    policy_epoch,
                    result: res,
                })
                .await;
        });
    }

    pub fn approve_and_commit_pack_install(
        &self,
        preview: InstallIntentPreview,
        files: Vec<ImportBundleFile>,
        approval_id: String,
        policy_epoch: u64,
        capabilities: Option<desk_protocol::Capabilities>,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotImportCommitted(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        if !desk_protocol::is_capability_available(
            capabilities.as_ref(),
            desk_protocol::CapabilityId::BotsTemplates,
        ) {
            let _ = tx.try_send(BackendMsg::BotImportCommitted(Err(
                "봇 설치 승인 기능을 사용할 수 없습니다.".to_string(),
            )));
            return;
        }
        if let Err(err) = preview.validate_forced_t1() {
            let _ = tx.try_send(BackendMsg::BotImportCommitted(Err(err.to_string())));
            return;
        }
        if files.is_empty() || approval_id.trim().is_empty() {
            let _ = tx.try_send(BackendMsg::BotImportCommitted(Err(
                "승인 식별자와 검증된 파일이 필요합니다.".to_string(),
            )));
            return;
        }
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let approved = match client.approve_pack_install_approval(&approval_id).await {
                Ok(resp) => resp,
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotImportCommitted(Err(err.to_string())))
                        .await;
                    return;
                }
            };
            if !approved.approved || approved.approval_id != approval_id {
                let _ = tx
                    .send(BackendMsg::BotImportCommitted(Err(
                        "설치 승인 응답이 일치하지 않거나 승인되지 않았습니다.".to_string(),
                    )))
                    .await;
                return;
            }
            match client
                .commit_pack_install(&desk_protocol::CommitPackInstallRequest {
                    intent_id: preview.intent_id.clone(),
                    preview_sha256: preview.preview_sha256.clone(),
                    approval_id,
                    policy_epoch,
                    files,
                })
                .await
            {
                Ok(committed) => {
                    let bot_id = committed
                        .bot_id
                        .unwrap_or_else(|| preview.intent_id.clone());
                    *active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
                    let _ = fetch_and_emit_bots(
                        &client,
                        &active_bot_slot,
                        &active_bot_conversations,
                        &tx,
                    )
                    .await;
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

    pub fn approve_and_commit_bot_import(
        &self,
        preview: InstallIntentPreview,
        files: Vec<ImportBundleFile>,
        policy_epoch: u64,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotImportCommitted(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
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
                    let _ = fetch_and_emit_bots(
                        &client,
                        &active_bot_slot,
                        &active_bot_conversations,
                        &tx,
                    )
                    .await;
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            if let Err(err) = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await
            {
                let _ = tx.send(BackendMsg::BotsError(Some(err))).await;
            }
        });
    }

    pub fn refresh_bot_messages(
        &self,
        bot_id: String,
        conversation_id: Option<String>,
        request_generation: Option<u64>,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            fetch_and_emit_bot_messages(&client, &bot_id, conversation_id, request_generation, &tx)
                .await;
        });
    }

    pub fn mark_bot_patch_handled(&self, bot_id: &str, patch_gen: u64) -> bool {
        let current_conn = self.connection_generation();
        let mut queues = self.bot_patch_queues.lock().expect("bot patch queues");
        let Some(entry) = queues
            .get_mut(bot_id)
            .filter(|entry| entry.connection == current_conn)
        else {
            return true;
        };
        entry.latest_handled_gen = entry.latest_handled_gen.max(patch_gen);
        let is_latest = patch_gen == entry.latest_issued_gen;
        if entry.last_completed_gen < patch_gen {
            entry.last_completed_gen = patch_gen;
            if is_latest {
                self.last_bot_patch_completed_at
                    .lock()
                    .expect("bot patch completed at")
                    .insert(bot_id.to_string(), Instant::now());
            }
        }
        is_latest
    }

    pub fn has_in_flight_bot_metadata_patch(&self, bot_id: &str) -> bool {
        let current_conn = self.connection_generation();
        let queue_in_flight = self
            .bot_patch_queues
            .lock()
            .expect("bot patch queues")
            .get(bot_id)
            .is_some_and(|entry| {
                entry.connection == current_conn
                    && entry.latest_issued_gen > entry.latest_handled_gen
            });
        let direct_in_flight = self
            .active_bot_patches
            .lock()
            .expect("bot metadata patches")
            .get(bot_id)
            .is_some_and(|&count| count > 0);
        queue_in_flight || direct_in_flight
    }

    pub fn has_in_flight_bot_model_patch(&self, bot_id: &str) -> bool {
        self.active_bot_model_patches
            .lock()
            .expect("bot model patches")
            .get(bot_id)
            .is_some_and(|&count| count > 0)
    }

    #[cfg(test)]
    pub fn has_in_flight_bot_patch(&self, bot_id: &str) -> bool {
        self.has_in_flight_bot_metadata_patch(bot_id) || self.has_in_flight_bot_model_patch(bot_id)
    }

    pub fn should_apply_bot_metadata_snapshot(&self, bot_id: &str, requested_at: Instant) -> bool {
        if self.has_in_flight_bot_metadata_patch(bot_id) {
            return false;
        }
        self.last_bot_patch_completed_at
            .lock()
            .expect("bot patch completed at")
            .get(bot_id)
            .is_none_or(|done_at| requested_at >= *done_at)
    }

    pub fn should_apply_bot_model_snapshot(&self, bot_id: &str, requested_at: Instant) -> bool {
        if self.has_in_flight_bot_model_patch(bot_id) {
            return false;
        }
        self.last_bot_model_patch_completed_at
            .lock()
            .expect("bot model patch completed at")
            .get(bot_id)
            .is_none_or(|done_at| requested_at >= *done_at)
    }

    #[cfg(test)]
    pub fn should_apply_bot_snapshot(&self, bot_id: &str, requested_at: Instant) -> bool {
        self.should_apply_bot_metadata_snapshot(bot_id, requested_at)
            && self.should_apply_bot_model_snapshot(bot_id, requested_at)
    }

    #[cfg(test)]
    pub fn begin_bot_model_patch_for_test(&self, bot_id: &str) {
        increment_bot_patch_counter(&self.active_bot_model_patches, bot_id);
    }

    #[cfg(test)]
    pub fn finish_bot_model_patch_for_test(&self, bot_id: &str, succeeded: bool) {
        decrement_bot_patch_counter(&self.active_bot_model_patches, bot_id);
        if succeeded {
            record_bot_patch_completed(&self.last_bot_model_patch_completed_at, bot_id);
        }
    }

    pub fn clear_bot_patch_state(&self, bot_id: &str) {
        self.bot_patch_queues
            .lock()
            .expect("bot patch queues")
            .remove(bot_id);
        self.active_bot_patches
            .lock()
            .expect("bot metadata patches")
            .remove(bot_id);
        self.active_bot_model_patches
            .lock()
            .expect("bot model patches")
            .remove(bot_id);
        self.last_bot_patch_completed_at
            .lock()
            .expect("bot patch completed at")
            .remove(bot_id);
        self.last_bot_model_patch_completed_at
            .lock()
            .expect("bot model patch completed at")
            .remove(bot_id);
    }

    pub(crate) fn clear_all_bot_patch_state(&self) {
        self.bot_patch_queues
            .lock()
            .expect("bot patch queues")
            .clear();
        self.active_bot_patches
            .lock()
            .expect("bot metadata patches")
            .clear();
        self.active_bot_model_patches
            .lock()
            .expect("bot model patches")
            .clear();
        self.last_bot_patch_completed_at
            .lock()
            .expect("bot patch completed at")
            .clear();
        self.last_bot_model_patch_completed_at
            .lock()
            .expect("bot model patch completed at")
            .clear();
    }

    pub fn patch_bot_settings(&self, bot_id: String, patch: impl Into<BotPatch>) -> u64 {
        let patch = patch.into();
        let seen_subagents = patch.seen_subagents();
        let (client_opt, tx) = self.scoped_client();
        let connection = tx.connection();
        let (patch_gen, tx_to_send) = {
            let mut queues = self.bot_patch_queues.lock().expect("bot patch queues");
            let entry = queues.entry(bot_id.clone()).or_default();
            if entry.connection != connection {
                *entry = BotPatchQueueEntry {
                    connection,
                    ..Default::default()
                };
            }
            entry.latest_issued_gen = entry.latest_issued_gen.wrapping_add(1).max(1);
            let patch_gen = entry.latest_issued_gen;
            let sender = if client_opt.is_some() {
                let needs_worker = entry.tx.as_ref().is_none_or(|tx| tx.is_closed());
                if needs_worker {
                    let (q_tx, mut q_rx) =
                        tokio::sync::mpsc::unbounded_channel::<(u64, DeskClient, BotPatch)>();
                    let bot_id_worker = bot_id.clone();
                    let worker_tx = tx.clone();
                    let queues_ref = self.bot_patch_queues.clone();
                    let completed_ref = self.last_bot_patch_completed_at.clone();
                    let rt_gen_ref = self.realtime_gen.clone();
                    self.runtime.spawn(async move {
                        while let Some((queued_gen, client, queued_patch)) = q_rx.recv().await {
                            let PatchedBot { result, subagents } =
                                queued_patch.send(&client, &bot_id_worker).await;
                            let completed_at = Instant::now();
                            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
                            if same_connection
                                && let Ok(mut queues) = queues_ref.lock()
                                && let Some(entry) = queues.get_mut(&bot_id_worker)
                                && entry.connection == connection
                            {
                                entry.last_completed_gen = entry.last_completed_gen.max(queued_gen);
                                if let Ok(mut completed) = completed_ref.lock() {
                                    completed.insert(bot_id_worker.clone(), completed_at);
                                }
                            }
                            let _ = worker_tx
                                .send(BackendMsg::BotSettingsPatched {
                                    bot_id: bot_id_worker.clone(),
                                    patch_gen: queued_gen,
                                    result,
                                    subagent_config: subagents,
                                })
                                .await;
                        }
                    });
                    entry.tx = Some(q_tx.clone());
                    Some(q_tx)
                } else {
                    entry.tx.clone()
                }
            } else {
                None
            };
            (patch_gen, sender)
        };

        let Some(client) = client_opt else {
            let _ = tx.try_send(BackendMsg::BotSettingsPatched {
                bot_id,
                patch_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                subagent_config: seen_subagents,
            });
            return patch_gen;
        };

        if let Some(q_tx) = tx_to_send
            && let Err(err) = q_tx.send((patch_gen, client, patch))
        {
            let _ = tx.try_send(BackendMsg::BotSettingsPatched {
                bot_id,
                patch_gen,
                result: Err(err.to_string()),
                subagent_config: seen_subagents,
            });
        }
        patch_gen
    }

    pub fn patch_bot_subagent_config(&self, bot_id: String, subagent_config: BotSubagentConfig) {
        let patch = BotPatchRequest {
            subagent_config: Some(subagent_config),
            ..Default::default()
        };
        self.patch_bot_settings(bot_id, patch);
    }

    pub fn submit_bot_genui(&self, bot_id: String, block_id: String, values: serde_json::Value) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        let rt_slot = self.realtime_slot.clone();
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.submit_bot_genui(&bot_id, &block_id, values).await {
                Ok(_) => {
                    let scope_res =
                        fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    tx.refresh_snapshot(&client, &rt_slot).await;
                    scope_res
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn run_bot_prompt_with_options(
        self: &Arc<Self>,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
    ) {
        self.run_bot_prompt_inner(
            bot_id,
            prompt,
            deep_drill,
            Vec::new(),
            None,
            None,
            crate::composer::build_protocol_attachments,
        );
    }

    pub(crate) fn run_bot_prompt_with_options_and_attachments(
        self: &Arc<Self>,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
        attachments: Vec<crate::composer::ComposerAttachment>,
        ticket: crate::bots_pane::BotPromptTicket,
    ) {
        self.run_bot_prompt_inner(
            bot_id,
            prompt,
            deep_drill,
            attachments,
            None,
            Some(ticket),
            crate::composer::build_protocol_attachments,
        );
    }

    pub(crate) fn run_bot_prompt_with_material_ref(
        self: &Arc<Self>,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
        attachments: Vec<crate::composer::ComposerAttachment>,
        material_ref: Option<desk_protocol::parity::ProjectMaterialRef>,
        ticket: crate::bots_pane::BotPromptTicket,
    ) {
        self.run_bot_prompt_inner(
            bot_id,
            prompt,
            deep_drill,
            attachments,
            material_ref,
            Some(ticket),
            crate::composer::build_protocol_attachments,
        );
    }

    pub fn run_bot_inline_prompt(&self, bot_id: String, prompt: String) {
        self.spawn_bot_prompt(
            bot_id,
            prompt,
            None,
            Vec::new(),
            None,
            BotPromptRoute::Inline,
            crate::composer::build_protocol_attachments,
        );
    }

    pub(crate) fn run_bot_prompt_inner(
        self: &Arc<Self>,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
        attachments: Vec<crate::composer::ComposerAttachment>,
        material_ref: Option<desk_protocol::parity::ProjectMaterialRef>,
        ticket: Option<crate::bots_pane::BotPromptTicket>,
        prepare: impl FnOnce(
            &[crate::composer::ComposerAttachment],
        ) -> Result<Vec<desk_protocol::MessageAttachment>, String>
        + Send
        + 'static,
    ) {
        let route = match ticket {
            Some(ticket) => BotPromptRoute::Ticket {
                ticket,
                backend: Arc::clone(self),
            },
            None => BotPromptRoute::Action,
        };
        self.spawn_bot_prompt(
            bot_id,
            prompt,
            deep_drill,
            attachments,
            material_ref,
            route,
            prepare,
        );
    }

    fn spawn_bot_prompt(
        &self,
        bot_id: String,
        prompt: String,
        deep_drill: Option<bool>,
        attachments: Vec<crate::composer::ComposerAttachment>,
        material_ref: Option<desk_protocol::parity::ProjectMaterialRef>,
        route: BotPromptRoute,
        prepare: impl FnOnce(
            &[crate::composer::ComposerAttachment],
        ) -> Result<Vec<desk_protocol::MessageAttachment>, String>
        + Send
        + 'static,
    ) {
        let reply = route.reply();
        let client = match &route {
            BotPromptRoute::Ticket { ticket, .. } => self
                .client_for_draft_scope(ticket)
                .map(|client| (client, ticket.generation)),
            BotPromptRoute::Action | BotPromptRoute::Inline => self.tagged_client(),
        };
        let Some((client, connection)) = client else {
            let err = BOT_SEND_OFFLINE_KO.to_string();
            let tx = self.scoped_tx(self.connection_generation());
            let _ = tx.try_send(bot_prompt_result(reply, Err(err)));
            return;
        };
        let cycle = client.gate().connection_cycle();
        let owned = matches!(reply, BotPromptReply::Ticket(_));
        if !owned {
            *self.active_bot_slot.lock().expect("active bot slot") = Some(bot_id.clone());
        }
        let tx = self.scoped_tx(connection);
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            if !owned {
                let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            }
            let protocol_attachments = if attachments.is_empty() {
                Vec::new()
            } else {
                match tokio::task::spawn_blocking(move || prepare(&attachments)).await {
                    Ok(Ok(encoded)) => encoded,
                    Ok(Err(err)) => {
                        finish_bot_prompt(&tx, reply, Err(err)).await;
                        return;
                    }
                    Err(err) => {
                        finish_bot_prompt(
                            &tx,
                            reply,
                            Err(format!("첨부 파일 인코딩에 실패했습니다: {err}")),
                        )
                        .await;
                        return;
                    }
                }
            };
            let expired = || route.expired(cycle);
            let changed = || Err("연결이 바뀌어 보내지 않았어요. 다시 시도해 주세요.".to_string());
            if expired() {
                finish_bot_prompt(&tx, reply, changed()).await;
                return;
            }
            let client_msg_id = format!(
                "gpui-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let has_material_ref = material_ref.is_some();
            let trimmed = prompt.trim();
            let body = desk_protocol::BotChatSendRequest {
                content: trimmed.to_string(),
                prompt: (!trimmed.is_empty()).then(|| trimmed.to_string()),
                text: None,
                conversation_id: conv
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned),
                client_message_id: Some(client_msg_id),
                deep_drill,
                attachments: protocol_attachments,
                material_ref,
            };
            let result = match client.send_bot_message_request(&bot_id, &body).await {
                Ok(_) if owned => Ok(()),
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await,
                Err(DeskError::HttpStatus {
                    status: 404 | 405, ..
                }) if has_material_ref => Err(
                    "이 서버는 자료가 연결된 봇 메시지 전송을 지원하지 않습니다. 초안과 자료는 유지됩니다."
                        .to_string(),
                ),
                Err(DeskError::HttpStatus {
                    status: 404 | 405, ..
                }) => {
                    if expired() {
                        finish_bot_prompt(&tx, reply, changed()).await;
                        return;
                    }
                    let fallback_prompt = if prompt.trim().is_empty() {
                        "[첨부 파일]".to_string()
                    } else {
                        prompt.clone()
                    };
                    match client.create_bot_run(&bot_id, &fallback_prompt, None).await {
                        Ok(_) if owned => Ok(()),
                        Ok(_) => {
                            fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await
                        }
                        Err(err) => Err(bot_send_failure(&tx, &err).await),
                    }
                }
                Err(err) => Err(bot_send_failure(&tx, &err).await),
            };
            finish_bot_prompt(&tx, reply, result).await;
        });
    }

    pub fn update_bot_write_mode(&self, bot_id: String, write_mode: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        increment_bot_patch_counter(&self.active_bot_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        let active_patches = self.active_bot_patches.clone();
        let completed_ref = self.last_bot_patch_completed_at.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let patch_res = client
                .patch_bot(
                    &bot_id,
                    &BotPatchRequest {
                        write_mode: Some(write_mode),
                        ..Default::default()
                    },
                )
                .await;
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_patches, &bot_id);
            }
            let result = match patch_res {
                Ok(_) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn stop_bot_conversation(&self, bot_id: String, conversation_id: Option<String>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        let conv = conversation_id
            .filter(|id| !id.trim().is_empty())
            .or_else(|| self.active_bot_conversation(&bot_id));
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let result = if let Some(conv_id) = conv {
                match client.stop_bot_conversation(&bot_id, &conv_id).await {
                    Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, Some(&conv_id), &tx).await,
                    Err(DeskError::HttpStatus {
                        status: 404 | 405, ..
                    }) => match client
                        .patch_bot(
                            &bot_id,
                            &BotPatchRequest {
                                state: Some("paused".to_string()),
                                ..Default::default()
                            },
                        )
                        .await
                    {
                        Ok(_) => {
                            fetch_and_emit_bots(
                                &client,
                                &active_bot_slot,
                                &active_bot_conversations,
                                &tx,
                            )
                            .await
                        }
                        Err(err) => Err(err.to_string()),
                    },
                    Err(err) => Err(err.to_string()),
                }
            } else {
                match client
                    .patch_bot(
                        &bot_id,
                        &BotPatchRequest {
                            state: Some("paused".to_string()),
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(_) => {
                        fetch_and_emit_bots(
                            &client,
                            &active_bot_slot,
                            &active_bot_conversations,
                            &tx,
                        )
                        .await
                    }
                    Err(err) => Err(err.to_string()),
                }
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        increment_bot_patch_counter(&self.active_bot_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        let active_ref = self.active_bot_patches.clone();
        let completed_ref = self.last_bot_patch_completed_at.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let patch = BotPatchRequest {
                approval_mode: Some(approval_mode),
                autonomy_level: Some(autonomy_level),
                ..Default::default()
            };
            let patch_outcome = match client.patch_bot(&bot_id, &patch).await {
                Ok(_) => Ok(()),
                Err(DeskError::HttpStatus { status: 400, .. }) => {
                    let fallback = BotPatchRequest {
                        autonomy_level: Some(autonomy_level),
                        ..Default::default()
                    };
                    client.patch_bot(&bot_id, &fallback).await.map(|_| ())
                }
                Err(err) => Err(err),
            };
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_ref, &bot_id);
            }
            let result = match patch_outcome {
                Ok(()) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn patch_bot_model(&self, bot_id: String, harness: Option<String>, model: Option<String>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotModelPatchFailed {
                bot_id,
                message: "Not connected to Nara server".to_string(),
            });
            return;
        };
        increment_bot_patch_counter(&self.active_bot_model_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_ref = self.active_bot_model_patches.clone();
        let completed_ref = self.last_bot_model_patch_completed_at.clone();
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let patch = BotPatchRequest {
                agent_harness: Some(harness),
                model: Some(model),
                ..Default::default()
            };
            let patch_outcome = client.patch_bot(&bot_id, &patch).await;
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_ref, &bot_id);
            }
            match patch_outcome {
                Ok(_) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    let result =
                        fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        increment_bot_patch_counter(&self.active_bot_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        let active_ref = self.active_bot_patches.clone();
        let completed_ref = self.last_bot_patch_completed_at.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let patch = BotPatchRequest {
                state: Some(next_state),
                ..Default::default()
            };
            let patch_outcome = client.patch_bot(&bot_id, &patch).await;
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_ref, &bot_id);
            }
            let result = match patch_outcome {
                Ok(_) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn update_bot_avatar_seed(&self, bot_id: String, avatar_seed: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        increment_bot_patch_counter(&self.active_bot_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        let active_ref = self.active_bot_patches.clone();
        let completed_ref = self.last_bot_patch_completed_at.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let patch = BotPatchRequest {
                avatar_seed: Some(avatar_seed),
                ..Default::default()
            };
            let patch_outcome = client.patch_bot(&bot_id, &patch).await;
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_ref, &bot_id);
            }
            let result = match patch_outcome {
                Ok(_) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub(crate) fn load_bot_pages(&self, bot_id: String, page_id: Option<String>, serial: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client.read_bot_pages(&bot_id, page_id.as_deref()).await,
                None => desk_protocol::bot_pages::PageView::Failed(None),
            };
            let _ = tx
                .send(BackendMsg::BotPagesLoaded {
                    bot_id,
                    serial,
                    result,
                })
                .await;
        });
    }

    pub(crate) fn revoke_bot_page(&self, bot_id: String, page_id: String, serial: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .revoke_bot_page(&bot_id, &page_id)
                    .await
                    .map(|_| ())
                    .map_err(|err| err.to_string()),
                None => Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::BotPageRevoked {
                    bot_id,
                    page_id,
                    serial,
                    result,
                })
                .await;
        });
    }

    pub(crate) fn load_bot_dashboard(&self, bot_id: String, serial: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let (result, revoked, forbidden) = match client {
                Some(client) => match client.get_bot_dashboard(&bot_id).await {
                    Ok(view) => (Ok(view), false, false),
                    Err(err) => {
                        let revoked = desk_protocol::parity::is_dashboard_revoked_error(&err);
                        let forbidden = err.is_forbidden();
                        (Err(err.to_string()), revoked, forbidden)
                    }
                },
                None => (
                    Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                    false,
                    false,
                ),
            };
            let _ = tx
                .send(BackendMsg::BotDashboardLoaded {
                    bot_id,
                    serial,
                    result,
                    revoked,
                    forbidden,
                })
                .await;
        });
    }

    pub(crate) fn load_bot_memory(&self, bot_id: String, include_inactive: bool, serial: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let (result, forbidden) = match client {
                Some(client) => match client.list_bot_memory(&bot_id, include_inactive).await {
                    Ok(list) => (Ok(list), false),
                    Err(err) => {
                        let forbidden = err.is_forbidden();
                        (Err(safe_bot_memory_load_error(&err)), forbidden)
                    }
                },
                None => (Err("Nara 서버에 연결되지 않았습니다.".to_string()), false),
            };
            let _ = tx
                .send(BackendMsg::BotMemoryLoaded {
                    bot_id,
                    serial,
                    result,
                    forbidden,
                    patch_receipt: None,
                })
                .await;
        });
    }

    pub(crate) fn load_project_materials(
        &self,
        project_id: String,
        query: Option<String>,
        limit: Option<u32>,
        serial: u64,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let (result, forbidden) = match client {
                Some(client) => match client
                    .list_project_materials(&project_id, query.as_deref(), limit)
                    .await
                {
                    Ok(list) => (Ok(list), false),
                    Err(err) => {
                        let forbidden = err.is_forbidden();
                        (Err(err.to_string()), forbidden)
                    }
                },
                None => (Err("Nara 서버에 연결되지 않았습니다.".to_string()), false),
            };
            let _ = tx
                .send(BackendMsg::ProjectMaterialsLoaded {
                    project_id,
                    serial,
                    result,
                    forbidden,
                })
                .await;
        });
    }

    pub(crate) fn load_harness_progress(
        &self,
        project_id: Option<String>,
        provider: Option<String>,
        serial: u64,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .list_harness_progress(project_id.as_deref(), provider.as_deref())
                    .await
                    .map_err(|err| err.to_string()),
                None => Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::HarnessProgressLoaded { serial, result })
                .await;
        });
    }

    pub(crate) fn load_harness_progress_detail(&self, run_id: String, serial: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .get_harness_progress(&run_id)
                    .await
                    .map_err(|err| err.to_string()),
                None => Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::HarnessProgressDetailLoaded { serial, result })
                .await;
        });
    }

    pub(crate) fn load_project_material_detail(
        &self,
        project_id: String,
        material_id: String,
        for_send: bool,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .get_project_material(&project_id, &material_id, for_send)
                    .await
                    .map_err(|err| err.to_string()),
                None => Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::ProjectMaterialDetailLoaded { project_id, result })
                .await;
        });
    }

    pub(crate) fn load_bot_result_checklist(&self, bot_id: String, block_id: String) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .get_bot_result_checklist(&bot_id, &block_id)
                    .await
                    .map_err(|err| {
                        let not_found = matches!(err, DeskError::HttpStatus { status: 404, .. });
                        (not_found, err.to_string())
                    }),
                None => Err((false, "Nara 서버에 연결되지 않았습니다.".to_string())),
            };
            let _ = tx
                .send(BackendMsg::BotResultChecklistLoaded {
                    bot_id,
                    block_id,
                    result,
                })
                .await;
        });
    }

    pub(crate) fn patch_bot_result_checklist_item(
        &self,
        bot_id: String,
        block_id: String,
        item_id: String,
        checked: bool,
        conversation_id: Option<String>,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => client
                    .patch_bot_result_checklist_item(
                        &bot_id,
                        &block_id,
                        &item_id,
                        checked,
                        conversation_id.as_deref(),
                    )
                    .await
                    .map_err(|err| err.to_string()),
                None => Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::BotResultChecklistItemPatched {
                    bot_id,
                    block_id,
                    item_id,
                    checked,
                    result,
                })
                .await;
        });
    }

    pub(crate) fn run_bot_dashboard_action(
        &self,
        bot_id: String,
        action: String,
        preview_sha256: Option<String>,
        serial: u64,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let (result, revoked, forbidden) = match client {
                Some(client) => {
                    let action_res = match action.as_str() {
                        "confirm" => {
                            let sha = preview_sha256.unwrap_or_default();
                            client
                                .confirm_bot_dashboard(&bot_id, &sha, None, None)
                                .await
                        }
                        "delete" => client.delete_bot_dashboard(&bot_id).await,
                        "restore" => client.restore_bot_dashboard(&bot_id).await,
                        "revoke" => client.revoke_bot_dashboard(&bot_id).await,
                        _ => Err(DeskError::InvalidConfig(format!(
                            "unsupported dashboard action: {action}"
                        ))),
                    };
                    match action_res {
                        Ok(_) => match client.get_bot_dashboard(&bot_id).await {
                            Ok(view) => (Ok(view), false, false),
                            Err(err) => (
                                Err(err.to_string()),
                                desk_protocol::parity::is_dashboard_revoked_error(&err),
                                err.is_forbidden(),
                            ),
                        },
                        Err(err) => (
                            Err(err.to_string()),
                            desk_protocol::parity::is_dashboard_revoked_error(&err),
                            err.is_forbidden(),
                        ),
                    }
                }
                None => (
                    Err("Nara 서버에 연결되지 않았습니다.".to_string()),
                    false,
                    false,
                ),
            };
            let _ = tx
                .send(BackendMsg::BotDashboardLoaded {
                    bot_id,
                    serial,
                    result,
                    revoked,
                    forbidden,
                })
                .await;
        });
    }

    pub(crate) fn save_bot_memory_draft(
        &self,
        bot_id: String,
        note_id: Option<String>,
        payload: serde_json::Value,
        serial: u64,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let Some(client) = client else {
                let _ = tx
                    .send(BackendMsg::BotMemoryMutationFailed {
                        bot_id,
                        serial,
                        edit_note_id: note_id,
                        conflict_code: None,
                        forbidden: false,
                        message: "Nara 서버에 연결되지 않았습니다.".to_string(),
                    })
                    .await;
                return;
            };
            let is_edit = note_id.is_some();
            let res = match &note_id {
                Some(nid) => client.update_bot_memory(&bot_id, nid, &payload).await,
                None => client.create_bot_memory(&bot_id, &payload).await,
            };
            match res {
                Ok(receipt) => {
                    let patch_receipt = is_edit.then_some(receipt.note);
                    let (list_res, forbidden) = match client.list_bot_memory(&bot_id, true).await {
                        Ok(list) => (Ok(list), false),
                        Err(err) => (Err(err.to_string()), err.is_forbidden()),
                    };
                    let _ = tx
                        .send(BackendMsg::BotMemoryLoaded {
                            bot_id,
                            serial,
                            result: list_res,
                            forbidden,
                            patch_receipt,
                        })
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotMemoryMutationFailed {
                            bot_id,
                            serial,
                            edit_note_id: note_id,
                            conflict_code: desk_protocol::parity::extract_memory_conflict_code(
                                &err,
                            ),
                            forbidden: err.is_forbidden(),
                            message: err.to_string(),
                        })
                        .await;
                }
            }
        });
    }

    pub(crate) fn run_bot_memory_action(
        &self,
        bot_id: String,
        action: String,
        note_id: Option<String>,
        expected_rev: i64,
        body_sha256: Option<String>,
        serial: u64,
    ) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let Some(client) = client else {
                let _ = tx
                    .send(BackendMsg::BotMemoryMutationFailed {
                        bot_id,
                        serial,
                        edit_note_id: None,
                        conflict_code: None,
                        forbidden: false,
                        message: "Nara 서버에 연결되지 않았습니다.".to_string(),
                    })
                    .await;
                return;
            };
            let res = match (action.as_str(), note_id) {
                ("approve", Some(nid)) => client
                    .approve_bot_memory(
                        &bot_id,
                        &nid,
                        &serde_json::json!({
                            "expectedRev": expected_rev,
                            "expectedBodySha256": body_sha256.unwrap_or_default(),
                            "pinned": false,
                            "priority": 0,
                        }),
                    )
                    .await
                    .map(|_| ()),
                ("forget", Some(nid)) => client
                    .forget_bot_memory(&bot_id, &nid, expected_rev)
                    .await
                    .map(|_| ()),
                ("expire", _) => client.expire_bot_memory(&bot_id, None).await.map(|_| ()),
                _ => {
                    let _ = tx
                        .send(BackendMsg::BotMemoryMutationFailed {
                            bot_id,
                            serial,
                            edit_note_id: None,
                            conflict_code: None,
                            forbidden: false,
                            message: format!("지원하지 않는 기억 작업입니다: {action}"),
                        })
                        .await;
                    return;
                }
            };
            match res {
                Ok(()) => {
                    let (list_res, forbidden) = match client.list_bot_memory(&bot_id, true).await {
                        Ok(list) => (Ok(list), false),
                        Err(err) => (Err(err.to_string()), err.is_forbidden()),
                    };
                    let _ = tx
                        .send(BackendMsg::BotMemoryLoaded {
                            bot_id,
                            serial,
                            result: list_res,
                            forbidden,
                            patch_receipt: None,
                        })
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotMemoryMutationFailed {
                            bot_id,
                            serial,
                            edit_note_id: None,
                            conflict_code: desk_protocol::parity::extract_memory_conflict_code(
                                &err,
                            ),
                            forbidden: err.is_forbidden(),
                            message: err.to_string(),
                        })
                        .await;
                }
            }
        });
    }

    pub fn import_bot_skill_zip(&self, bot_id: String, zip_base64: String, filename: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let req = ImportBotSkillZipRequest {
                zip_base64,
                file_name: (!filename.trim().is_empty()).then_some(filename),
                skill_id: None,
            };
            let result = match client.import_bot_skill_zip(&bot_id, &req).await {
                Ok(_) => match client.list_bot_skills(&bot_id).await {
                    Ok(skills) => {
                        let _ = tx
                            .send(BackendMsg::BotSkillsLoaded { bot_id, skills })
                            .await;
                        Ok(())
                    }
                    Err(err) => Err(err.to_string()),
                },
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn unpin_bot_skill(&self, bot_id: String, skill_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.unpin_bot_skill(&bot_id, &skill_id).await {
                Ok(_) => match client.list_bot_skills(&bot_id).await {
                    Ok(skills) => {
                        let _ = tx
                            .send(BackendMsg::BotSkillsLoaded { bot_id, skills })
                            .await;
                        Ok(())
                    }
                    Err(err) => Err(err.to_string()),
                },
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn load_bot_delegate_compositions(
        &self,
        connection: u64,
        request: u64,
        project_id: String,
    ) {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return;
        }
        let client = slot.clone();
        drop(slot);
        let tx = self.ui_tx.clone();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotDelegateAfCompositionsLoaded {
                connection,
                request,
                project_id,
                result: Err("Not connected to server".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .list_af_compositions(&project_id)
                .await
                .map(Box::new)
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotDelegateAfCompositionsLoaded {
                    connection,
                    request,
                    project_id,
                    result,
                })
                .await;
        });
    }

    pub fn delegate_bot_af(
        &self,
        connection: u64,
        request: u64,
        bot_id: String,
        req: desk_protocol::BotDelegateAfRequest,
    ) {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return;
        }
        let client = slot.clone();
        drop(slot);
        let tx = self.ui_tx.clone();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotDelegateAfCompleted {
                connection,
                request,
                target_is_room: false,
                target_id: bot_id,
                result: Err("Not connected to server".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .delegate_bot_af(&bot_id, &req)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotDelegateAfCompleted {
                    connection,
                    request,
                    target_is_room: false,
                    target_id: bot_id,
                    result,
                })
                .await;
        });
    }

    pub fn delegate_room_af(
        &self,
        connection: u64,
        request: u64,
        room_id: String,
        req: desk_protocol::RoomDelegateAfRequest,
    ) {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return;
        }
        let client = slot.clone();
        drop(slot);
        let tx = self.ui_tx.clone();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotDelegateAfCompleted {
                connection,
                request,
                target_is_room: true,
                target_id: room_id,
                result: Err("Not connected to server".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .delegate_room_af(&room_id, &req)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotDelegateAfCompleted {
                    connection,
                    request,
                    target_is_room: true,
                    target_id: room_id,
                    result,
                })
                .await;
        });
    }

    pub fn install_bot_skill_release(
        &self,
        bot_id: String,
        req: desk_protocol::InstallBotSkillReleaseRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotSkillReleaseInstalled {
                bot_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = match client.install_bot_skill_release(&bot_id, &req).await {
                Ok(installed) => {
                    if let Ok(skills) = client.list_bot_skills(&bot_id).await {
                        let _ = tx
                            .send(BackendMsg::BotSkillsLoaded {
                                bot_id: bot_id.clone(),
                                skills,
                            })
                            .await;
                    }
                    Ok(installed)
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx
                .send(BackendMsg::BotSkillReleaseInstalled { bot_id, result })
                .await;
        });
    }

    pub fn upload_bot_tone_file(&self, bot_id: String, filename: String, content: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let req = UploadBotToneRequest {
                file_name: filename,
                content: Some(content),
                content_base64: None,
            };
            let result = match client.upload_bot_tone(&bot_id, &req).await {
                Ok(resp) => {
                    let _ = tx
                        .send(BackendMsg::BotToneLoaded {
                            bot_id,
                            tone_file: Some(resp.tone),
                        })
                        .await;
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn remove_bot_tone_file(&self, bot_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.remove_bot_tone(&bot_id).await {
                Ok(_) => {
                    let _ = tx
                        .send(BackendMsg::BotToneLoaded {
                            bot_id,
                            tone_file: None,
                        })
                        .await;
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn delete_bot(&self, bot_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotDeleted {
                connection: tx.connection(),
                bot_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.delete_bot(&bot_id).await {
                Ok(true) => {
                    tx.run_if_current(|| {
                        let mut slot = active_bot_slot.lock().expect("active_bot");
                        if slot.as_deref() == Some(bot_id.as_str()) {
                            *slot = None;
                        }
                        if let Ok(mut map) = active_bot_conversations.lock() {
                            map.remove(&bot_id);
                        }
                    });
                    Ok(())
                }
                Ok(false) => Err("봇을 삭제하지 못했습니다.".to_string()),
                Err(err) => Err(err.to_string()),
            };
            let succeeded = result.is_ok();
            let _ = tx
                .send(BackendMsg::BotDeleted {
                    connection: tx.connection(),
                    bot_id: bot_id.clone(),
                    result,
                })
                .await;
            if succeeded {
                let _ =
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await;
            }
            let _ = tx.send(BackendMsg::BotsBusy(false)).await;
        });
    }

    pub fn toggle_bots_estop(&self, active: bool) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client.set_bots_estop(active).await {
                Ok(_) => {
                    let _ = tx.refresh_connectors(&client).await;
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        increment_bot_patch_counter(&self.active_bot_patches, &bot_id);
        let connection = tx.connection();
        let rt_gen_ref = self.realtime_gen.clone();
        let active_ref = self.active_bot_patches.clone();
        let completed_ref = self.last_bot_patch_completed_at.clone();
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let existing = match client.get_bot_detail(&bot_id).await {
                Ok(detail) => detail.capabilities,
                Err(err) => {
                    if rt_gen_ref.load(Ordering::Acquire) == connection {
                        decrement_bot_patch_counter(&active_ref, &bot_id);
                    }
                    let reason = err.refusal_message().unwrap_or_else(|| {
                        "봇 정보를 읽지 못해 브라우저 권한을 저장하지 않았습니다.".to_string()
                    });
                    let _ = tx.send(BackendMsg::BotsActionResult(Err(reason))).await;
                    return;
                }
            };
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
            let patch_outcome = client.patch_bot(&bot_id, &patch).await;
            let same_connection = rt_gen_ref.load(Ordering::Acquire) == connection;
            if same_connection {
                decrement_bot_patch_counter(&active_ref, &bot_id);
            }
            let result = match patch_outcome {
                Ok(_) => {
                    if same_connection {
                        record_bot_patch_completed(&completed_ref, &bot_id);
                    }
                    fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn resolve_bot_browser_wall(&self, bot_id: String, action: String, run_id: Option<String>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotBrowserWallResolveFailed { bot_id, run_id });
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Not connected to Nara server".to_string(),
            )));
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let result = match client
                .resolve_bot_browser_wall(&bot_id, &action, run_id.as_deref())
                .await
            {
                Ok(resp) => {
                    let resolved_bot_id = if resp.bot_id.trim().is_empty() {
                        bot_id
                    } else {
                        resp.bot_id
                    };
                    let resolved_run_id =
                        resp.run_id.filter(|rid| !rid.trim().is_empty()).or(run_id);
                    let _ = tx
                        .send(BackendMsg::BotBrowserWallResolved {
                            bot_id: resolved_bot_id,
                            run_id: resolved_run_id,
                        })
                        .await;
                    fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                        .await
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotBrowserWallResolveFailed { bot_id, run_id })
                        .await;
                    Err(err.to_string())
                }
            };
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn refresh_connectors(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let _ = fetch_and_emit_connectors(&client, &tx).await;
        });
    }

    pub fn upsert_and_test_connector(&self, request_gen: u64, req: UpsertConnectorRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ConnectorUpserted {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            match client.upsert_unified_connector(&req).await {
                Ok(connector) => {
                    let _ = client.test_unified_connector(&connector.id).await;
                    let _ = tx.refresh_connectors(&client).await;
                    let _ = tx
                        .send(BackendMsg::ConnectorUpserted {
                            request_gen,
                            result: Ok(connector),
                        })
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::ConnectorUpserted {
                            request_gen,
                            result: Err(format_bot_channel_binding_error_ko(&err)),
                        })
                        .await;
                }
            }
        });
    }

    pub fn test_connector(&self, id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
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
                Err(err) => Err(format_refusal_or_fallback(
                    &err,
                    "연결을 확인하지 못했습니다",
                )),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn sync_connector(&self, id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let msg = match client.sync_connector(&id).await {
                Ok(v) => {
                    let count = v.get("fetchedCount").and_then(|c| c.as_u64()).unwrap_or(0);
                    Ok(format!("동기화 완료 · 새 항목 {count}건"))
                }
                Err(err) => Err(format_refusal_or_fallback(
                    &err,
                    "연결을 동기화하지 못했습니다",
                )),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn delete_connector(&self, id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let msg = match client.delete_unified_connector(&id).await {
                Ok(()) => Ok("연결이 해제되었습니다.".to_string()),
                Err(err) => Err(format_refusal_or_fallback(
                    &err,
                    "연결을 해제하지 못했습니다",
                )),
            };
            let _ = fetch_and_emit_connectors(&client, &tx).await;
            let _ = tx.send(BackendMsg::ConnectorActionDone(msg)).await;
        });
    }

    pub fn start_connector_oauth(&self, request_gen: u64, id: String, req: OAuthStartRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ConnectorOAuthStarted {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .start_connector_oauth(&id, &req)
                .await
                .map_err(|e| format_refusal_or_fallback(&e, "OAuth 인증을 시작하지 못했습니다"));
            let _ = tx
                .send(BackendMsg::ConnectorOAuthStarted {
                    request_gen,
                    result,
                })
                .await;
        });
    }

    pub fn complete_connector_oauth(
        &self,
        request_gen: u64,
        id: String,
        req: OAuthCompleteRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::ConnectorUpserted {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .complete_connector_oauth(&id, &req)
                .await
                .map_err(|e| format_refusal_or_fallback(&e, "OAuth 연결을 완료하지 못했습니다"));
            let _ = tx.refresh_connectors(&client).await;
            let _ = tx
                .send(BackendMsg::ConnectorUpserted {
                    request_gen,
                    result,
                })
                .await;
        });
    }

    pub fn upsert_bot_binding(
        &self,
        bot_id: String,
        connector_id: String,
        mode: BotChannelBindingMode,
        owner_only_chat: bool,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let body = UpsertBotBindingRequest {
                mode,
                owner_only_chat: Some(owner_only_chat),
                allowlist: None,
            };
            let res = client
                .upsert_bot_channel_binding(&bot_id, &connector_id, &body)
                .await
                .map_err(|e| format_bot_channel_binding_error_ko(&e));
            if let Ok(bindings) = client.list_bot_channel_bindings(&bot_id).await {
                let _ = tx
                    .send(BackendMsg::BotBindingsLoaded { bot_id, bindings })
                    .await;
            }
            let _ = tx.refresh_connectors(&client).await;
            let _ = tx.send(BackendMsg::BotsActionResult(res.map(|_| ()))).await;
        });
    }

    pub fn delete_bot_binding(&self, bot_id: String, connector_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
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
            let _ = tx.refresh_connectors(&client).await;
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn execute_outbound_send_approval(&self, card: BotApprovalCard) {
        self.decide_bot_approval_card(card, true);
    }

    pub fn answer_bot_approval_card(&self, card: BotApprovalCard, selected_option: String) {
        self.decide_bot_approval_with_option(card, true, Some(selected_option));
    }

    pub fn decide_bot_approval_card(&self, card: BotApprovalCard, approve: bool) {
        self.decide_bot_approval_with_option(card, approve, None);
    }

    fn decide_bot_approval_with_option(
        &self,
        card: BotApprovalCard,
        approve: bool,
        selected_option: Option<String>,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let is_skill_script = card.is_skill_script();
        let conn_gen = tx.connection();
        if is_skill_script
            && self
                .read_only_script_conn_gen
                .lock()
                .ok()
                .is_some_and(|slot| *slot == Some(conn_gen))
        {
            let _ = tx.try_send(BackendMsg::BotSendReadOnly);
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                crate::bots_pane::READ_ONLY_SEND_NOTICE.to_string(),
            )));
            return;
        }
        let script_in_flight_guard = if is_skill_script {
            match ScriptApprovalInFlightGuard::acquire(
                &self.in_flight_script_approvals,
                (conn_gen, card.approval_id.clone()),
            ) {
                Some(guard) => Some(guard),
                None => return,
            }
        } else {
            None
        };
        let read_only_slot = Arc::clone(&self.read_only_script_conn_gen);
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        let rt_slot = self.realtime_slot.clone();
        let conv = self.active_bot_conversation(&card.bot_id);
        self.runtime.spawn(async move {
            let _script_guard = script_in_flight_guard;
            let _ = tx.send(BackendMsg::BotsBusy(true)).await;
            let is_needs_you = card.source == "needs_you_run"
                || card.approval_id.starts_with("needs_you:")
                || card.descriptor.action_class == "resume_run";
            let result = if let Some(chosen) = selected_option.as_deref() {
                if is_needs_you {
                    client
                        .answer_needs_you_card(&card, chosen)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                } else {
                    client
                        .decide_bot_approval(
                            &card.approval_id,
                            &card.payload_sha256,
                            card.policy_epoch,
                            if approve { "approve" } else { "deny" },
                            Some(chosen),
                        )
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            } else if is_needs_you {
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
                        Err(err) if err.to_string().contains("is already approved") => client
                            .execute_connector_send(&preview.connector_id, &req)
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                        Err(err) => Err(err.to_string()),
                    }
                } else {
                    match client
                        .execute_bot_approval(
                            &card.bot_id,
                            &card.approval_id,
                            Some(&card.payload_sha256),
                            Some(card.policy_epoch),
                        )
                        .await
                    {
                        Ok(_) => Ok(()),
                        Err(err) if is_skill_script => {
                            if is_skill_script_read_only_error(&err) {
                                let locked = tx
                                    .run_if_current(|| {
                                        if let Ok(mut slot) = read_only_slot.lock() {
                                            *slot = Some(conn_gen);
                                        }
                                    })
                                    .is_some();
                                if locked {
                                    let _ = tx.send(BackendMsg::BotSendReadOnly).await;
                                }
                            }
                            Err(format_skill_script_error_ko(&err))
                        }
                        Err(err) => Err(err.to_string()),
                    }
                }
            } else {
                let deny_res = match client
                    .decide_bot_approval(
                        &card.approval_id,
                        &card.payload_sha256,
                        card.policy_epoch,
                        "deny",
                        Some("rejected_from_gpui"),
                    )
                    .await
                {
                    Ok(_) => Ok(()),
                    Err(err)
                        if !is_skill_script && err.to_string().contains("is already approved") =>
                    {
                        client
                            .deny_bot_approval(
                                (!card.bot_id.trim().is_empty()).then_some(card.bot_id.as_str()),
                                &card.approval_id,
                                Some(&card.payload_sha256),
                                Some(card.policy_epoch),
                                Some("rejected_from_gpui"),
                            )
                            .await
                            .map(|_| ())
                    }
                    Err(err) => Err(err),
                };
                match deny_res {
                    Ok(()) => Ok(()),
                    Err(err) if is_skill_script => {
                        if is_skill_script_read_only_error(&err) {
                            let locked = tx
                                .run_if_current(|| {
                                    if let Ok(mut slot) = read_only_slot.lock() {
                                        *slot = Some(conn_gen);
                                    }
                                })
                                .is_some();
                            if locked {
                                let _ = tx.send(BackendMsg::BotSendReadOnly).await;
                            }
                        }
                        Err(format_skill_script_error_ko(&err))
                    }
                    Err(err) => Err(err.to_string()),
                }
            };
            tx.refresh_snapshot(&client, &rt_slot).await;
            let _ = fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                .await;
            if let Ok(cards) = client.list_bot_approvals().await {
                let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
            }
            if !card.bot_id.is_empty() {
                let _ = fetch_and_emit_bot_scope(&client, &card.bot_id, conv.as_deref(), &tx).await;
            }
            let _ = tx.send(BackendMsg::BotsActionResult(result)).await;
        });
    }

    pub fn create_bot_routine(&self, bot_id: String, req: CreateBotRoutineRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::RoutineSaved(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.create_bot_routine(&bot_id, &req).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    Ok(saved.routine_id)
                }
                Err(err) => Err(format_automation_api_error_ko(&err)),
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let err = "Nara 서버에 연결되지 않았습니다.".to_string();
            if from_modal {
                let _ = tx.try_send(BackendMsg::RoutineSaved(Err(err)));
            } else {
                let _ = tx.try_send(BackendMsg::BotsActionResult(Err(err)));
            }
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.patch_bot_routine(&bot_id, &routine_id, &patch).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    Ok(saved.routine_id)
                }
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            if from_modal {
                let _ = tx.send(BackendMsg::RoutineSaved(res)).await;
            } else {
                let _ = tx.send(BackendMsg::BotsActionResult(res.map(|_| ()))).await;
            }
        });
    }

    pub fn delete_bot_routine(&self, bot_id: String, routine_id: String, from_modal: bool) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let err = "Nara 서버에 연결되지 않았습니다.".to_string();
            if from_modal {
                let _ = tx.try_send(BackendMsg::RoutineSaved(Err(err)));
            } else {
                let _ = tx.try_send(BackendMsg::BotsActionResult(Err(err)));
            }
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.delete_bot_routine(&bot_id, &routine_id).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await,
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            if from_modal {
                let _ = tx
                    .send(BackendMsg::RoutineSaved(res.map(|()| routine_id)))
                    .await;
            } else {
                let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
            }
        });
    }

    pub fn triangulate_bot_genui(&self, bot_id: String, block_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotGenUiTriangulated {
                bot_id,
                block_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .triangulate_bot_genui(&bot_id, &block_id)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::BotGenUiTriangulated {
                    bot_id,
                    block_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn triangulate_room_card(&self, room_id: String, card_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::RoomCardTriangulated {
                room_id,
                card_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .triangulate_room_card(&room_id, &card_id)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::RoomCardTriangulated {
                    room_id,
                    card_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn dry_run_bot_routine(&self, bot_id: String, routine_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::RoutineDryRunResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client
                .dry_run_bot_routine_preview(&bot_id, &routine_id)
                .await
            {
                Ok(preview) => {
                    let mut parts = Vec::new();
                    let header = if preview.summary.trim().is_empty() {
                        if preview.ok {
                            "사전 점검 완료 (실제 실행 없음)"
                        } else {
                            "사전 점검 경고·오류 발견 (실제 실행 없음)"
                        }
                    } else {
                        preview.summary.trim()
                    };
                    parts.push(format!("{routine_id}: {header}"));
                    if !preview.state.trim().is_empty() {
                        parts.push(format!("상태: {}", preview.state.trim()));
                    }
                    if let Some(label) = preview
                        .dry_run
                        .next_run_label
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    {
                        parts.push(format!("다음 실행: {label}"));
                    }
                    if !preview.dry_run.warnings.is_empty() {
                        parts.push(format!("경고 {}건", preview.dry_run.warnings.len()));
                    }
                    if !preview.dry_run.errors.is_empty() {
                        parts.push(format!("오류 {}건", preview.dry_run.errors.len()));
                    }
                    if preview.routine_remained_paused {
                        parts.push("일시정지 유지됨".to_string());
                    }
                    if preview.external_writes_attempted > 0 {
                        parts.push(format!(
                            "외부 쓰기 시도 {}건",
                            preview.external_writes_attempted
                        ));
                    }
                    Ok(parts.join(" · "))
                }
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            let _ = tx.send(BackendMsg::RoutineDryRunResult(res)).await;
        });
    }

    /// Loads calendar routines, occurrences, and upcoming runs from `GET /api/schedules/calendar`.
    pub fn load_schedule_calendar(
        &self,
        request_gen: u64,
        start_ms: i64,
        end_ms: i64,
        tz_offset_minutes: i32,
        upcoming_limit: usize,
    ) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::ScheduleCalendarLoaded {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_schedule_calendar(start_ms, end_ms, tz_offset_minutes, upcoming_limit)
                .await
                .map_err(|err| format_automation_api_error_ko(&err));
            let _ = tx
                .send(BackendMsg::ScheduleCalendarLoaded {
                    request_gen,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/search/transcripts` and posts [`BackendMsg::TranscriptSearchLoaded`].
    pub fn search_transcripts(
        &self,
        request_gen: u64,
        query: ServerTranscriptSearchQuery,
        append: bool,
    ) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::TranscriptSearchLoaded {
                request_gen,
                append,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .search_transcripts_server(&query)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::TranscriptSearchLoaded {
                    request_gen,
                    append,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/usage/report` and posts [`BackendMsg::UsageReportLoaded`].
    pub fn load_usage_report(&self, request_gen: u64, query: UsageReportQuery) {
        let project_id = query.project_id.clone();
        let from = query.from.clone();
        let to = query.to.clone();
        let Some((client, connection)) = self.tagged_client() else {
            let connection = self.connection_generation();
            let _ = self.ui_tx.try_send(BackendMsg::UsageReportLoaded {
                connection,
                request_gen,
                project_id,
                from,
                to,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_report(&query)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageReportLoaded {
                    connection,
                    request_gen,
                    project_id,
                    from,
                    to,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `POST /api/usage/breakdown` and posts [`BackendMsg::UsageBreakdownLoaded`].
    pub fn load_usage_breakdown(&self, request_gen: u64, req: UsageBreakdownRequest) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::UsageBreakdownLoaded {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_usage_breakdown(&req)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageBreakdownLoaded {
                    request_gen,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/usage/limits` and posts [`BackendMsg::UsageServerLimitsLoaded`].
    pub fn load_usage_server_limits(&self) {
        let generation = self.connection_generation();
        let Some((request, client)) = self.quota_request(generation, &self.quota_requests.report)
        else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_rate_limits()
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageServerLimitsLoaded(
                    generation, request, res,
                ))
                .await;
        });
    }

    /// Queries `GET /api/usage/budgets` and posts [`BackendMsg::UsageBudgetsLoaded`].
    pub fn load_usage_budgets(&self, request_gen: u64, tz_offset_minutes: i32) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::UsageBudgetsLoaded {
                connection,
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_budgets_with_tz(Some(tz_offset_minutes))
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageBudgetsLoaded {
                    connection,
                    request_gen,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/usage/settings` and posts [`BackendMsg::UsageSettingsLoaded`].
    pub fn load_usage_settings(&self, request_gen: u64) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_settings()
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageSettingsLoaded {
                    connection,
                    request_gen,
                    saved: false,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/usage/sessions/{id}` and posts [`BackendMsg::UsageSessionLoaded`].
    pub fn load_usage_session(
        &self,
        request_gen: u64,
        session_id: String,
        query: UsageReportQuery,
    ) {
        let from = query.from.clone();
        let to = query.to.clone();
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::UsageSessionLoaded {
                connection,
                session_id,
                request_gen,
                from,
                to,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_session_with_query(&session_id, &query)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageSessionLoaded {
                    connection,
                    session_id,
                    request_gen,
                    from,
                    to,
                    result: res,
                })
                .await;
        });
    }

    pub fn refresh_status_bar_session_usage(&self, session_id: String) {
        self.refresh_status_bar_session_usage_for_conversation(session_id, None);
    }

    pub fn refresh_status_bar_session_usage_for_conversation(
        &self,
        session_id: String,
        conversation_id: Option<String>,
    ) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_session_for_conversation(
                    &session_id,
                    conversation_id.as_deref(),
                    &UsageReportQuery::default(),
                )
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::StatusBarSessionUsageLoaded {
                    connection,
                    session_id,
                    conversation_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn refresh_status_bar_today_usage(&self, date_ymd: String, tz_offset_minutes: i32) {
        let Some(client) = self.current_desk_client() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let query = UsageReportQuery {
            from: Some(date_ymd.clone()),
            to: Some(date_ymd.clone()),
            project_id: None,
            provider: None,
            tz_offset_minutes: Some(tz_offset_minutes),
        };
        self.runtime.spawn(async move {
            let res = client
                .get_usage_report(&query)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::StatusBarTodayUsageLoaded {
                    date_ymd,
                    result: res,
                })
                .await;
        });
    }

    /// Queries `GET /api/usage/projects/{id}` and posts [`BackendMsg::UsageProjectLoaded`].
    pub fn load_usage_project(&self, request_gen: u64, project_id: String) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_usage_project(&project_id)
                .await
                .map_err(|err| err.to_string());
            let _ = tx
                .send(BackendMsg::UsageProjectLoaded {
                    connection,
                    request_gen,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    /// Exports `GET /api/usage/export.csv` to the user's Downloads folder (or temp fallback).
    pub fn export_usage_csv(&self, query: UsageReportQuery) {
        let Some(client) = self.current_desk_client() else {
            let _ = self.ui_tx.try_send(BackendMsg::UsageCsvExported(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.export_usage_csv(&query).await {
                Ok(csv) => {
                    let from_part = query.from.as_deref().unwrap_or("start");
                    let to_part = query.to.as_deref().unwrap_or("today");
                    let sanitize = |s: &str| -> String {
                        s.chars()
                            .map(|c| {
                                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                                    c
                                } else {
                                    '_'
                                }
                            })
                            .collect()
                    };
                    let filename = format!(
                        "agentflow-usage-{}-to-{}.csv",
                        sanitize(from_part),
                        sanitize(to_part)
                    );
                    let dir = std::env::var_os("HOME")
                        .map(std::path::PathBuf::from)
                        .map(|h| h.join("Downloads"))
                        .filter(|p| p.is_dir())
                        .unwrap_or_else(std::env::temp_dir);
                    let dest = dir.join(filename);
                    std::fs::write(&dest, csv.as_bytes())
                        .map(|()| dest.to_string_lossy().to_string())
                        .map_err(|err| err.to_string())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::UsageCsvExported(res)).await;
        });
    }

    /// Triggers an immediate live run for a bot routine via `POST /api/bots/:botId/routines/:routineId/run`.
    pub fn run_bot_routine(&self, bot_id: String, routine_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.run_bot_routine(&bot_id, &routine_id).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await,
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    /// Fetches a bot's routine list and opens `RoutineModal` populated with the matching routine.
    pub fn open_schedule_routine_for_edit(&self, bot_id: String, routine_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let (routines_res, workflows_res) = tokio::join!(
                client.list_bot_routines(&bot_id),
                client.list_bot_workflows(&bot_id),
            );
            if !tx.current() {
                return;
            }
            match routines_res
                .map(|routines| routines.into_iter().find(|r| r.routine_id == routine_id))
            {
                Ok(Some(routine)) => {
                    let _ = tx
                        .send(BackendMsg::OpenRoutineModal {
                            bot_id,
                            routine: Some(routine),
                            workflows: workflows_res.ok(),
                        })
                        .await;
                }
                Ok(None) => {
                    let _ = tx
                        .send(BackendMsg::BotsActionResult(Err(
                            "선택한 스케줄 루틴을 찾을 수 없습니다. 새로고침해 주세요.".to_string(),
                        )))
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::BotsActionResult(Err(
                            format_automation_api_error_ko(&err),
                        )))
                        .await;
                }
            }
        });
    }

    pub fn create_bot_workflow(&self, bot_id: String, req: CreateBotWorkflowRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkflowSaved(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.create_bot_workflow(&bot_id, &req).await {
                Ok(saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    Ok(saved.workflow_id)
                }
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            let _ = tx.send(BackendMsg::WorkflowSaved(res)).await;
        });
    }

    pub fn patch_bot_workflow(
        &self,
        bot_id: String,
        saved: Box<WorkflowDefinitionRecord>,
        patch: PatchBotWorkflowRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::WorkflowSaved(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match send_workflow_edits(&client, &saved, &patch).await {
                Ok(WorkflowEditOutcome::Clash { latest, labels }) => {
                    let _ = tx
                        .send(BackendMsg::WorkflowClashed { latest, labels })
                        .await;
                    return;
                }
                Ok(WorkflowEditOutcome::Saved) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    Ok(saved.workflow_id)
                }
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            let _ = tx.send(BackendMsg::WorkflowSaved(res)).await;
        });
    }

    pub fn delete_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.delete_bot_workflow(&bot_id, &workflow_id).await {
                Ok(_) => fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await,
                Err(err) => Err(format_automation_api_error_ko(&err)),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn dry_run_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::WorkflowDryRunResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .dry_run_bot_workflow(&bot_id, &workflow_id)
                .await
                .map_err(|e| format_automation_api_error_ko(&e));
            let _ = tx.send(BackendMsg::WorkflowDryRunResult(res)).await;
        });
    }

    pub fn run_bot_workflow(&self, bot_id: String, workflow_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::BotsActionResult(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.run_bot_workflow(&bot_id, &workflow_id).await {
                Ok(run) => {
                    let _ = fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await;
                    if let Ok(trace) = client.get_workflow_run_steps(&run.workflow_run_id).await {
                        let _ = tx
                            .send(BackendMsg::WorkflowStepsLoaded {
                                select_in_ui: true,
                                result: Ok(trace),
                            })
                            .await;
                    }
                    Ok(())
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::BotsActionResult(res)).await;
        });
    }

    pub fn inspect_workflow_run(&self, run_id: String) {
        self.fetch_workflow_run_steps(run_id, true);
    }

    pub fn refresh_workflow_run_trace(&self, run_id: String) {
        self.fetch_workflow_run_steps(run_id, false);
    }

    fn fetch_workflow_run_steps(&self, run_id: String, select_in_ui: bool) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_workflow_run_steps(&run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::WorkflowStepsLoaded {
                    select_in_ui,
                    result: res,
                })
                .await;
        });
    }

    pub fn cancel_workflow_run(&self, bot_id: String, run_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
        self.runtime.spawn(async move {
            let res = match client.cancel_workflow_run(&run_id).await {
                Ok(_) => {
                    if let Ok(trace) = client.get_workflow_run_steps(&run_id).await {
                        let _ = tx
                            .send(BackendMsg::WorkflowStepsLoaded {
                                select_in_ui: true,
                                result: Ok(trace),
                            })
                            .await;
                    }
                    fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let conv = self.active_bot_conversation(&bot_id);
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
                        let _ = tx
                            .send(BackendMsg::WorkflowStepsLoaded {
                                select_in_ui: true,
                                result: Ok(trace),
                            })
                            .await;
                    }
                    fetch_and_emit_bot_scope(&client, &bot_id, conv.as_deref(), &tx).await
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
        let connection = self.connection_generation();
        let resync_epoch = self.host_status_epoch.load(Ordering::Acquire);
        let request_seq = self.host_status_req_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let rt_gen = self.realtime_gen.clone();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_host_status().await.map_err(|e| e.to_string());
            if rt_gen.load(Ordering::Acquire) != connection {
                return;
            }
            let _ = tx
                .send(BackendMsg::HostStatusLoaded {
                    connection,
                    resync_epoch,
                    request_seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn fetch_health_studio(&self, days: u32, request_gen: u64) {
        let Some(client) = self.client_slot.lock().ok().and_then(|g| g.clone()) else {
            let _ = self.ui_tx.try_send(BackendMsg::HealthStudioLoaded {
                request_gen,
                snapshot: desk_protocol::HealthStudioSnapshot {
                    health_error: Some("Nara 서버에 연결되지 않았습니다".to_string()),
                    ..Default::default()
                },
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let (health_res, hill_res) = tokio::join!(
                client.get_bot_skill_health_summary(days),
                client.get_hill_climb_runs(50),
            );
            let snapshot = desk_protocol::HealthStudioSnapshot {
                health_summary: health_res.as_ref().ok().cloned(),
                health_error: health_res.err().map(|e| e.to_string()),
                repro_runs: None,
                repro_error: None,
                hill_climb_runs: hill_res.as_ref().ok().cloned(),
                hill_climb_error: hill_res.err().map(|e| e.to_string()),
            };
            let _ = tx
                .send(BackendMsg::HealthStudioLoaded {
                    request_gen,
                    snapshot,
                })
                .await;
        });
    }

    pub fn start_hill_climb_run(&self, req: desk_protocol::StartHillClimbRequest) {
        let Some(client) = self.client_slot.lock().ok().and_then(|g| g.clone()) else {
            let _ = self.ui_tx.try_send(BackendMsg::HillClimbRunStarted(Err(
                "Nara 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .start_hill_climb_run(&req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::HillClimbRunStarted(res)).await;
        });
    }

    pub fn resume_host(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::HostResumeResult(Err(
                HOST_RESUME_NO_ANSWER.to_string()
            )));
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .resume_host()
                .await
                .map_err(|err| format_host_resume_error(&err));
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

    pub fn list_af_compositions(&self, connection: u64, project_id: String) {
        let slot = self.client_slot.lock().expect("client slot");
        if self.connection_generation() != connection {
            return;
        }
        let request = self
            .composition_lists
            .lock()
            .expect("composition lists")
            .begin(connection, &project_id);
        let client = slot.clone();
        drop(slot);
        let Some(client) = client else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionsLoaded {
                connection,
                request,
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .list_af_compositions(&project_id)
                .await
                .map_err(|e| e.to_string())
                .and_then(|list| {
                    if list.project == project_id {
                        Ok(Box::new(list))
                    } else {
                        Err(format!(
                            "Unexpected composition list project: {}",
                            list.project
                        ))
                    }
                });
            let _ = tx
                .send(BackendMsg::AfCompositionsLoaded {
                    connection,
                    request,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn load_af_composition_detail(
        &self,
        connection: u64,
        request: u64,
        project_id: String,
        composition_id: String,
    ) {
        let slot = self.client_slot.lock().expect("client");
        if self.connection_generation() != connection {
            return;
        }
        let client = slot.clone();
        drop(slot);
        let Some(client) = client else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionDetailLoaded {
                connection,
                request,
                project_id,
                composition_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_af_composition(&project_id, &composition_id)
                .await
                .map_err(|e| e.to_string())
                .and_then(|detail| {
                    if detail.project == project_id && detail.item.id == composition_id {
                        Ok(Box::new(detail))
                    } else {
                        Err("Unexpected composition detail target".to_string())
                    }
                });
            let _ = tx
                .send(BackendMsg::AfCompositionDetailLoaded {
                    connection,
                    request,
                    project_id,
                    composition_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn finish_composition_list(&self, connection: u64, project: &str, request: u64) -> bool {
        self.composition_lists
            .lock()
            .expect("composition lists")
            .finish(connection, project, request)
    }

    pub fn check_af_composition(&self, project_id: String, yaml: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionChecked(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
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

    pub fn save_af_composition(
        &self,
        save: AfWorkflowSave,
        req: AfSaveCompositionRequest,
        registry: desk_protocol::ProviderRegistry,
    ) {
        let origin = if save.model_default.is_some() {
            self.ordered_settings_client(save.connection, None)
                .map(|(client, _, turn)| (client, Some(turn)))
        } else {
            self.client_for_view(save.connection)
                .map(|client| (client, None))
        };
        let Some((client, mut settings_turn)) = origin else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionSaved {
                save,
                default_error: None,
                project_id: req.project,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let active_connection = self.realtime_gen.clone();
        self.runtime.spawn(async move {
            if let Some(turn) = &mut settings_turn {
                turn.wait().await;
            }
            let result = client
                .save_af_composition(&save.id, &req)
                .await
                .map_err(|error| error.to_string())
                .and_then(|outcome| match outcome {
                    AfSaveCompositionOutcome::Saved(saved) if saved.id != save.id => {
                        Err(format!("Unexpected saved composition: {}", saved.id))
                    }
                    outcome => Ok(Box::new(outcome)),
                });
            let default_error = if let Some(default) = &save.model_default
                && matches!(result.as_deref(), Ok(AfSaveCompositionOutcome::Saved(_)))
                && active_connection.load(Ordering::Acquire) == save.connection
            {
                let patch = build_workflow_default_settings_patch_with_registry(
                    &registry,
                    &save.id,
                    Some(default),
                );
                client
                    .patch_settings(&patch)
                    .await
                    .err()
                    .map(|error| error.to_string())
            } else {
                None
            };
            drop(settings_turn);
            let _ = tx
                .send(BackendMsg::AfCompositionSaved {
                    save,
                    default_error,
                    project_id: req.project,
                    result,
                })
                .await;
        });
    }

    pub fn delete_af_composition(&self, project_id: String, id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfCompositionDeleted {
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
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
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_af_run(&req).await.map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::AfRunStarted(res)).await;
        });
    }

    pub fn open_af_review_status(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        connection: u64,
        project_id: String,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::AfParallelReview,
        ) {
            return false;
        }
        self.load_af_review_status(connection, project_id, false, None);
        true
    }

    pub fn refresh_af_review_status(&self, connection: u64, project_id: String) {
        self.load_af_review_status(connection, project_id, true, None);
    }

    pub fn load_af_review_status_gated(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        connection: u64,
        project_id: String,
        refresh: bool,
        request_seq: Option<u64>,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::AfParallelReview,
        ) {
            return false;
        }
        self.load_af_review_status(connection, project_id, refresh, request_seq);
        true
    }

    pub fn load_review_outcomes(&self, connection: u64, project_id: String, sequence: u64) {
        let client = self.client_for_view(connection);
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) => match client.get_review_outcomes(&project_id).await {
                    Ok(report) => Ok(report),
                    Err(DeskError::HttpStatus { status, .. }) => Err(Some(status)),
                    Err(_) => Err(None),
                },
                None => Err(None),
            };
            let _ = tx
                .send(BackendMsg::ReviewOutcomesLoaded {
                    connection,
                    project_id,
                    sequence,
                    result,
                })
                .await;
        });
    }

    fn load_af_review_status(
        &self,
        connection: u64,
        project_id: String,
        refresh: bool,
        request_seq: Option<u64>,
    ) {
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::AfReviewStatusLoaded {
                connection,
                project_id,
                request_seq,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_af_review_status(&project_id, refresh)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfReviewStatusLoaded {
                    connection,
                    project_id,
                    request_seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn update_af_review_config(
        &self,
        connection: u64,
        req: desk_protocol::UpdateAfReviewConfigRequest,
    ) {
        let project_id = req.project_id.clone();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::AfReviewConfigSaved {
                connection,
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .update_af_review_config(&req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfReviewConfigSaved {
                    connection,
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    pub fn update_af_review_policy(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        connection: u64,
        req: desk_protocol::UpdateAfReviewPolicyRequest,
        request_seq: Option<u64>,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::AfParallelReview,
        ) {
            return false;
        }
        let project_id = req.project_id.clone();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::AfReviewPolicySaved {
                connection,
                project_id,
                request_seq,
                result: Err(desk_protocol::AfReviewApiError {
                    code: None,
                    status: None,
                    message: "Nara 서버에 연결되지 않았습니다.".to_string(),
                }),
            });
            return true;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .update_af_review_policy(&req)
                .await
                .map(Box::new)
                .map_err(|e| desk_protocol::AfReviewApiError::from_desk_error(&e));
            let _ = tx
                .send(BackendMsg::AfReviewPolicySaved {
                    connection,
                    project_id,
                    request_seq,
                    result: res,
                })
                .await;
        });
        true
    }

    pub fn set_af_review_floor_gated(
        &self,
        capabilities: Option<&desk_protocol::Capabilities>,
        connection: u64,
        req: desk_protocol::UpdateAfReviewFloorRequest,
        request_seq: Option<u64>,
    ) -> bool {
        if !desk_protocol::is_capability_available(
            capabilities,
            desk_protocol::CapabilityId::AfParallelReview,
        ) {
            return false;
        }
        self.set_af_review_floor_with_seq(connection, req, request_seq);
        true
    }

    pub fn set_af_review_floor(
        &self,
        connection: u64,
        req: desk_protocol::UpdateAfReviewFloorRequest,
    ) {
        self.set_af_review_floor_with_seq(connection, req, None);
    }

    fn set_af_review_floor_with_seq(
        &self,
        connection: u64,
        req: desk_protocol::UpdateAfReviewFloorRequest,
        request_seq: Option<u64>,
    ) {
        let project_id = req.project_id.clone();
        let Some(client) = self.client_for_view(connection) else {
            let _ = self.ui_tx.try_send(BackendMsg::AfReviewFloorSaved {
                connection,
                project_id,
                request_seq,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .set_af_review_floor(&req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::AfReviewFloorSaved {
                    connection,
                    project_id,
                    request_seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn install_project_kit(&self, project_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::AfKitInstalled {
                project_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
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
                    format!(
                        "프로젝트 엔진 업데이트에 실패했습니다 (종료 코드 {}).",
                        op.code
                    )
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
        *self.active_qa_scope.lock().expect("active qa scope") =
            Some((project_id.clone(), af_run.clone()));
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let (req_res, nodes_res) = tokio::join!(
                client.list_qa_requests(project_id.as_deref(), af_run.as_deref()),
                client.list_qa_nodes()
            );
            let _ = tx
                .send(BackendMsg::QaNodesLoaded(
                    nodes_res.map_err(|e| e.to_string()),
                ))
                .await;
            let _ = tx
                .send(BackendMsg::QaRequestsLoaded {
                    project_id,
                    af_run,
                    result: req_res.map_err(|e| e.to_string()),
                })
                .await;
        });
    }

    pub fn refresh_mcp_marketplace(&self) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceLoaded(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            let (catalog_res, installs_res) = tokio::join!(
                client.get_mcp_marketplace_catalog(),
                client.list_mcp_marketplace_installs(),
            );
            let res = match (catalog_res, installs_res) {
                (Ok(catalog), Ok(installs)) => Ok((catalog, installs.installs)),
                (Err(err), _) | (_, Err(err)) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::McpMarketplaceLoaded(res)).await;
        });
    }

    pub fn preview_mcp_marketplace(&self, request_id: u64, req: McpMarketplacePreviewRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplacePreviewLoaded {
                request_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .preview_mcp_marketplace(&req)
                .await
                .map(Box::new)
                .map_err(|e| format_refusal_or_fallback(&e, "MCP 미리보기를 불러오지 못했습니다"));
            let _ = tx
                .send(BackendMsg::McpMarketplacePreviewLoaded { request_id, result })
                .await;
        });
    }

    pub fn preview_test_mcp_marketplace(
        &self,
        form_rev: Option<u64>,
        req: McpMarketplacePreviewTestRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplacePreviewTestLoaded {
                form_rev,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .preview_test_mcp_marketplace(&req)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::McpMarketplacePreviewTestLoaded { form_rev, result })
                .await;
        });
    }

    pub fn install_mcp_marketplace(&self, request_id: u64, req: McpMarketplaceInstallRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceInstalled {
                request_id: Some(request_id),
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let result = client
                .install_mcp_marketplace(&req)
                .await
                .map(|env| (Box::new(env.install), env.vault_warnings))
                .map_err(|e| format_refusal_or_fallback(&e, "MCP 도구를 설치하지 못했습니다"));
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
            let _ = tx
                .send(BackendMsg::McpMarketplaceInstalled {
                    request_id: Some(request_id),
                    result,
                })
                .await;
        });
    }

    pub fn preview_test_custom_mcp_marketplace(
        &self,
        form_rev: u64,
        req: McpCustomPreviewTestRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplacePreviewTestLoaded {
                form_rev: Some(form_rev),
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = client
                .preview_test_custom_mcp_marketplace(&req)
                .await
                .map(Box::new)
                .map_err(|e| format_refusal_or_fallback(&e, "직접 추가 MCP 연결 테스트 실패"));
            let _ = tx
                .send(BackendMsg::McpMarketplacePreviewTestLoaded {
                    form_rev: Some(form_rev),
                    result,
                })
                .await;
        });
    }

    pub fn install_custom_mcp_marketplace(&self, request_id: u64, req: McpCustomInstallRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceInstalled {
                request_id: Some(request_id),
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let result = client
                .install_custom_mcp_marketplace(&req)
                .await
                .map(|env| (Box::new(env.install), env.vault_warnings))
                .map_err(|e| format_refusal_or_fallback(&e, "직접 추가 MCP를 등록하지 못했습니다"));
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
            let _ = tx
                .send(BackendMsg::McpMarketplaceInstalled {
                    request_id: Some(request_id),
                    result,
                })
                .await;
        });
    }

    pub fn save_mcp_oauth_token(
        &self,
        request_id: u64,
        install_id: String,
        req: McpOAuthSaveTokenRequest,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpOAuthTokenSaved {
                request_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let result = client
                .save_mcp_oauth_token(&install_id, &req)
                .await
                .map(|env| (Box::new(env.install), env.vault_warnings))
                .map_err(|e| format_refusal_or_fallback(&e, "OAuth 토큰을 저장하지 못했습니다"));
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
            let _ = tx
                .send(BackendMsg::McpOAuthTokenSaved { request_id, result })
                .await;
        });
    }

    pub fn refresh_mcp_oauth_token(&self, install_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceActionResult {
                message: Some("Nara 서버에 연결되지 않았습니다.".to_string()),
                installs: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let message = match client.refresh_mcp_oauth_token(&install_id).await {
                Ok(env) => Some(format!(
                    "{} OAuth 토큰을 갱신했습니다.",
                    env.install.title_ko
                )),
                Err(err) => Some(format_refusal_or_fallback(
                    &err,
                    "OAuth 토큰을 갱신하지 못했습니다",
                )),
            };
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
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

    pub fn test_mcp_marketplace_install(&self, install_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceActionResult {
                message: Some("Nara 서버에 연결되지 않았습니다.".to_string()),
                installs: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let outcome = client.test_mcp_marketplace_install(&install_id).await;
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
            let message = match &outcome {
                Ok(resp) => match &resp.result {
                    McpServerTestResult::Ok { tool_count, .. } => {
                        Some(format!("연결 확인됨 ({tool_count}개 도구)"))
                    }
                    McpServerTestResult::Err { error, .. } => Some(format!("연결 오류: {error}")),
                },
                Err(err) => Some(format_refusal_or_fallback(err, "테스트 실패")),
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceActionResult {
                message: Some("Nara 서버에 연결되지 않았습니다.".to_string()),
                installs: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let req = McpMarketplaceToggleRequest {
                enabled: Some(enabled),
                target_providers: None,
                target_bot_ids: None,
                bot_id: None,
            };
            let action = client
                .toggle_mcp_marketplace_install(&install_id, &req)
                .await;
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
            let message = match action {
                Ok(env) => Some(if env.install.enabled {
                    format!("{} 활성화됨", env.install.title_ko)
                } else {
                    format!("{} 비활성화됨", env.install.title_ko)
                }),
                Err(err) => Some(format_refusal_or_fallback(&err, "상태 변경 실패")),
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
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::McpMarketplaceActionResult {
                message: Some("Nara 서버에 연결되지 않았습니다.".to_string()),
                installs: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let cache = self.mcp_preview_cache.clone();
        self.runtime.spawn(async move {
            let message = match client.uninstall_mcp_marketplace(&install_id).await {
                Ok(()) => Some("MCP 서버를 제거했습니다.".to_string()),
                Err(err) => Some(format_refusal_or_fallback(&err, "제거 실패")),
            };
            cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .invalidate_all();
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
                "Nara 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        let active_qa_scope = self.active_qa_scope.clone();
        self.runtime.spawn(async move {
            submit_qa_request(
                &client,
                &active_qa_scope,
                &tx,
                project_id,
                af_run,
                required_platforms,
            )
            .await;
        });
    }

    pub fn approve_qa_request(&self, request_id: String, expected_payload_sha256: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let active_qa_scope = self.active_qa_scope.clone();
        self.runtime.spawn(async move {
            match client
                .approve_qa_request(&request_id, &expected_payload_sha256)
                .await
            {
                Ok(updated) => {
                    refresh_qa_requests_after_mutation(
                        &client,
                        &active_qa_scope,
                        updated.project_id,
                        updated.af_run,
                        &tx,
                    )
                    .await;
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
        let active_qa_scope = self.active_qa_scope.clone();
        self.runtime.spawn(async move {
            match client.cancel_qa_job(&request_id, platform, attempt).await {
                Ok(_) => {
                    if let Ok(req) = client.get_qa_request(&request_id).await {
                        refresh_qa_requests_after_mutation(
                            &client,
                            &active_qa_scope,
                            req.project_id,
                            req.af_run,
                            &tx,
                        )
                        .await;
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
        let active_qa_scope = self.active_qa_scope.clone();
        self.runtime.spawn(async move {
            match client.rerun_qa_job(&request_id, platform).await {
                Ok(_) => {
                    if let Ok(req) = client.get_qa_request(&request_id).await {
                        refresh_qa_requests_after_mutation(
                            &client,
                            &active_qa_scope,
                            req.project_id,
                            req.af_run,
                            &tx,
                        )
                        .await;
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

    pub fn discard_qa_request(&self, request_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        let active_qa_scope = self.active_qa_scope.clone();
        self.runtime.spawn(async move {
            match client.discard_qa_request(&request_id).await {
                Ok(updated) => {
                    refresh_qa_requests_after_mutation(
                        &client,
                        &active_qa_scope,
                        updated.project_id,
                        updated.af_run,
                        &tx,
                    )
                    .await;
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

    pub fn refresh_rooms(&self, bot_id: Option<String>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .list_rooms(bot_id.as_deref())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::RoomsLoaded(res)).await;
        });
    }

    pub fn create_room(&self, req: CreateRoomRequest) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::RoomCreated(Err(
                "Nara 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        self.runtime.spawn(async move {
            match client.create_room(&req).await {
                Ok(room) => {
                    let _ = tx.send(BackendMsg::RoomCreated(Ok(room))).await;
                    if let Ok(rooms) = client.list_rooms(None).await {
                        let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
                    }
                }
                Err(err) => {
                    let _ = tx.send(BackendMsg::RoomCreated(Err(err.to_string()))).await;
                }
            }
        });
    }

    pub fn create_room_with_preset_bots(&self, plan: PresetRoomProvisionPlan) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::RoomCreated(Err(
                "Nara 서버에 연결되지 않았습니다".to_string(),
            )));
            return;
        };
        let active_bot_slot = self.active_bot_slot.clone();
        let active_bot_conversations = self.active_bot_conversations.clone();
        self.runtime.spawn(async move {
            let mut known_bots = match client.list_bots().await {
                Ok(bots) => bots,
                Err(err) => {
                    let _ = tx.send(BackendMsg::RoomCreated(Err(err.to_string()))).await;
                    return;
                }
            };

            let mut created_any = false;
            for helper in &plan.helper_bots {
                match ensure_preset_bot(&client, &mut known_bots, helper).await {
                    Ok((_, created)) => {
                        created_any |= created;
                    }
                    Err(err) => {
                        if created_any {
                            let _ = fetch_and_emit_bots(
                                &client,
                                &active_bot_slot,
                                &active_bot_conversations,
                                &tx,
                            )
                            .await;
                        }
                        let _ = tx.send(BackendMsg::RoomCreated(Err(err))).await;
                        return;
                    }
                }
            }

            let mut member_bot_ids = Vec::with_capacity(plan.member_bots.len());
            for member in &plan.member_bots {
                match ensure_preset_bot(&client, &mut known_bots, member).await {
                    Ok((bot_id, created)) => {
                        created_any |= created;
                        member_bot_ids.push(bot_id);
                    }
                    Err(err) => {
                        if created_any {
                            let _ = fetch_and_emit_bots(
                                &client,
                                &active_bot_slot,
                                &active_bot_conversations,
                                &tx,
                            )
                            .await;
                        }
                        let _ = tx.send(BackendMsg::RoomCreated(Err(err))).await;
                        return;
                    }
                }
            }

            let room_req = CreateRoomRequest {
                room_id: None,
                name: plan.room_name,
                mode: plan.mode.as_str().to_string(),
                coordinator_bot_id: member_bot_ids.first().cloned(),
                member_bot_ids,
                max_hops: plan.max_hops,
                starter_prompt: plan.starter_prompt,
            };

            let _ = fetch_and_emit_bots(&client, &active_bot_slot, &active_bot_conversations, &tx)
                .await;

            match client.create_room(&room_req).await {
                Ok(room) => {
                    let _ = tx.send(BackendMsg::RoomCreated(Ok(room))).await;
                    if let Ok(rooms) = client.list_rooms(None).await {
                        let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
                    }
                }
                Err(err) => {
                    let _ = tx.send(BackendMsg::RoomCreated(Err(err.to_string()))).await;
                }
            }
        });
    }

    pub fn load_room(&self, room_id: String) {
        self.read_room(room_id, None);
    }

    pub fn read_room(&self, room_id: String, revision: Option<u64>) {
        let generation = self.connection_generation();
        let Some(client) = self.client_for_view(generation) else {
            return;
        };
        let tx = self.scoped_tx(generation);
        let room_outbox_dir = self.room_outbox_dir.get().cloned();
        self.runtime.spawn(async move {
            let (res, page_res) = tokio::join!(
                async {
                    if revision.is_some() {
                        client.get_room_with_progress(&room_id).await
                    } else {
                        client.get_room(&room_id).await.map(|detail| (detail, None))
                    }
                },
                client.list_room_messages_page(&room_id, None, 40),
            );
            if let Ok((detail, _)) = &res {
                let scope = detail.room.room_send_scope.clone().unwrap_or_default();
                let scope =
                    crate::room_outbox::Session::new(&client, scope, generation, room_outbox_dir);
                let pending = crate::room_outbox::preview(scope.clone())
                    .await
                    .map_err(|err| err.to_string());
                let _ = tx
                    .send(BackendMsg::RoomDelivery {
                        generation,
                        room_id: room_id.clone(),
                        scope,
                        pending,
                        result: None,
                    })
                    .await;
            }
            let result = res.map_err(|e| safe_room_read_error(&e));
            let can_read_page = result.is_ok();
            let message = match revision {
                Some(revision) => BackendMsg::RoomRead {
                    room_id: room_id.clone(),
                    revision,
                    result,
                },
                None => BackendMsg::RoomDetailLoaded(result.map(|(detail, _)| detail)),
            };
            let _ = tx.send(message).await;
            if can_read_page && let Ok(page) = page_res {
                let _ = tx
                    .send(BackendMsg::RoomMessagesPageLoaded {
                        room_id,
                        before_seq: None,
                        result: Ok(Box::new(page)),
                    })
                    .await;
            }
        });
    }

    pub fn load_room_messages_page(
        &self,
        room_id: String,
        before_seq: Option<String>,
        limit: usize,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let res = client
                .list_room_messages_page(&room_id, before_seq.as_deref(), limit)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::RoomMessagesPageLoaded {
                    room_id,
                    before_seq,
                    result: res,
                })
                .await;
        });
    }

    pub fn load_bot_messages_page(
        &self,
        bot_id: String,
        conversation_id: Option<String>,
        before_seq: Option<String>,
        limit: usize,
        request_generation: Option<u64>,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let requested_at = Instant::now();
        self.runtime.spawn(async move {
            let res = client
                .list_bot_messages_page(
                    &bot_id,
                    conversation_id.as_deref(),
                    before_seq.as_deref(),
                    limit,
                )
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::BotMessagesPageLoaded {
                    bot_id,
                    requested_conversation_id: conversation_id,
                    request_generation,
                    before_seq,
                    requested_at,
                    result: res,
                })
                .await;
        });
    }

    pub fn load_tool_output_blob(&self, blob_id: String) {
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .get_tool_output_blob(&blob_id)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::ToolOutputBlobLoaded {
                    blob_id,
                    result: res,
                })
                .await;
        });
    }

    pub(crate) fn check_room_execution(&self, req: crate::bots_pane::room_execution_hold::Request) {
        let generation = req.session.generation;
        let client = self.client_for_view(generation);
        let tx = self.scoped_tx(generation);
        self.runtime.spawn(async move {
            let result = match client {
                Some(client) if tx.current() => {
                    req.session
                        .check_execution(
                            &client,
                            &req.room_id,
                            &req.client_id,
                            req.resume.as_deref(),
                        )
                        .await
                }
                _ => None,
            };
            let _ = tx.send(BackendMsg::RoomHoldResult(req, result)).await;
        });
    }

    pub fn send_room_message(
        &self,
        room_id: String,
        mut scope: crate::room_outbox::Session,
        action: crate::room_outbox::Action,
    ) {
        let generation = scope.generation;
        let client = self.client_for_view(generation);
        let epoch = self.realtime_gen.clone();
        let tx = self.scoped_tx(generation);
        self.runtime.spawn(async move {
            let result = match crate::room_outbox::deliver(
                client.as_ref(),
                &room_id,
                &mut scope,
                action,
                &epoch,
            )
            .await
            {
                Ok(detail) => Ok(detail),
                Err(err) => Err(match err.downcast_ref::<DeskError>() {
                    Some(err) => bot_send_failure(&tx, err).await,
                    None => err.to_string(),
                }),
            };
            let pending = crate::room_outbox::preview(scope.clone())
                .await
                .map_err(|err| err.to_string());
            scope.revision = std::time::Instant::now();
            let _ = tx
                .send(BackendMsg::RoomDelivery {
                    generation,
                    room_id,
                    scope,
                    pending,
                    result: Some(result),
                })
                .await;
        });
    }

    pub fn halt_room_bot(&self, room_id: String, bot_id: Option<String>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let res = match client
                .halt_room_target(&room_id, None, bot_id.as_deref())
                .await
            {
                Ok(detail) => Ok(detail),
                Err(DeskError::HttpStatus { status: 404, .. }) if bot_id.is_none() => client
                    .stop_room(&room_id, None)
                    .await
                    .map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::RoomActionResult(res)).await;
            if let Ok(rooms) = client.list_rooms(None).await {
                let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
            }
        });
    }

    pub fn commit_room_card(
        &self,
        room_id: String,
        card_id: String,
        req: CommitRoomCardRequest,
        fallback_bot_id: Option<String>,
    ) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::RoomCardCommitted {
                card_id,
                fallback_bot_id,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        self.runtime.spawn(async move {
            match client.commit_room_card(&room_id, &card_id, &req).await {
                Ok(mut committed) => {
                    if committed.detail.is_none()
                        && let Ok(detail) = client.get_room(&room_id).await
                    {
                        committed.detail = Some(detail);
                    }
                    let _ = tx
                        .send(BackendMsg::RoomCardCommitted {
                            card_id,
                            fallback_bot_id,
                            result: Ok(Box::new(committed)),
                        })
                        .await;
                    if let Ok(rooms) = client.list_rooms(None).await {
                        let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
                    }
                }
                Err(err) => {
                    let message = match &err {
                        DeskError::HttpStatus { status: 409, .. } => {
                            "이미 처리된 제안 카드입니다. 최신 상태를 불러왔습니다.".to_string()
                        }
                        DeskError::HttpStatus { status: 410, .. } => {
                            "제안 카드의 유효 시간이 만료되었습니다.".to_string()
                        }
                        _ => err.to_string(),
                    };
                    if let Ok(detail) = client.get_room(&room_id).await {
                        let _ = tx.send(BackendMsg::RoomDetailLoaded(Ok(detail))).await;
                    }
                    let _ = tx
                        .send(BackendMsg::RoomCardCommitted {
                            card_id,
                            fallback_bot_id,
                            result: Err(message),
                        })
                        .await;
                }
            }
        });
    }

    pub fn advance_room(&self, room_id: String, turn_seq: Option<i64>) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let req = AdvanceRoomRequest {
                turn_seq,
                handoff_to_bot_id: None,
                content: None,
            };
            let res = client
                .advance_room(&room_id, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(BackendMsg::RoomActionResult(res)).await;
        });
    }

    pub fn stop_room(&self, room_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            let res = match client.stop_room(&room_id, None).await {
                Ok(detail) => Ok(detail),
                Err(DeskError::HttpStatus { status: 404, .. }) => client
                    .halt_room(&room_id, None)
                    .await
                    .map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::RoomActionResult(res)).await;
            if let Ok(rooms) = client.list_rooms(None).await {
                let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
            }
        });
    }

    pub fn update_room_members(&self, room_id: String, req: UpdateRoomRequest, request_id: u64) {
        let (client, tx) = self.scoped_client();
        self.runtime.spawn(async move {
            let Some(client) = client else {
                let _ = tx
                    .send(BackendMsg::RoomMembersSaved {
                        room_id,
                        request_id,
                        result: Err(ROOM_MEMBERS_OFFLINE_MESSAGE.to_string()),
                    })
                    .await;
                return;
            };
            let result = client
                .update_room(&room_id, &req)
                .await
                .map_err(|err| room_members_refusal(&err));
            let _ = tx
                .send(BackendMsg::RoomMembersSaved {
                    room_id,
                    request_id,
                    result,
                })
                .await;
            if let Ok(rooms) = client.list_rooms(None).await {
                let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
            }
        });
    }

    pub fn archive_room(&self, room_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        let generation = tx.connection();
        self.runtime.spawn(async move {
            match client.archive_room(&room_id).await {
                Ok(()) => {
                    let _ = tx
                        .send(BackendMsg::RoomArchived {
                            generation,
                            result: Ok(room_id),
                        })
                        .await;
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::RoomArchived {
                            generation,
                            result: Err(err.to_string()),
                        })
                        .await;
                }
            }
        });
    }

    pub fn summarize_room_chain(&self, room_id: String, stop_active: bool) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            match client
                .summarize_room_chain(&room_id, stop_active, None, None)
                .await
            {
                Ok(_) => {
                    if let Ok(detail) = client.get_room(&room_id).await {
                        let _ = tx.send(BackendMsg::RoomActionResult(Ok(detail))).await;
                    }
                    if let Ok(rooms) = client.list_rooms(None).await {
                        let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
                    }
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::RoomActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    pub fn delete_room_queue_item(&self, room_id: String, queue_id: String) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            return;
        };
        self.runtime.spawn(async move {
            match client.delete_room_queue_item(&room_id, &queue_id).await {
                Ok(_) => {
                    if let Ok(detail) = client.get_room(&room_id).await {
                        let _ = tx.send(BackendMsg::RoomActionResult(Ok(detail))).await;
                    }
                    if let Ok(rooms) = client.list_rooms(None).await {
                        let _ = tx.send(BackendMsg::RoomsLoaded(Ok(rooms))).await;
                    }
                }
                Err(err) => {
                    let _ = tx
                        .send(BackendMsg::RoomActionResult(Err(err.to_string())))
                        .await;
                }
            }
        });
    }

    /// Fetches network status, paired devices, Tailscale status, and VPN probe.
    pub fn refresh_network_status(&self) {
        let net_gen = self.network_status_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkStatusLoaded {
                request_gen: net_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let net_slot = self.network_status_gen.clone();
        self.runtime.spawn(async move {
            let res = fetch_network_bundle(&client).await;
            if net_slot.load(Ordering::Acquire) == net_gen {
                let _ = tx
                    .send(BackendMsg::NetworkStatusLoaded {
                        request_gen: net_gen,
                        result: res,
                    })
                    .await;
            }
        });
    }

    /// Issues a single-use mobile pairing QR payload for the requested scope.
    pub fn issue_mobile_pair(&self, scope: Option<MobileScope>) {
        self.issue_mobile_pair_with_gen(scope, 0);
    }

    /// Issues a single-use mobile pairing QR payload tagged with a UI request generation.
    pub fn issue_mobile_pair_with_gen(&self, scope: Option<MobileScope>, request_gen: u64) {
        self.issue_mobile_pair_with_loopback_gen(scope, false, request_gen);
    }

    pub fn issue_mobile_pair_with_loopback_gen(
        &self,
        scope: Option<MobileScope>,
        allow_loopback: bool,
        request_gen: u64,
    ) {
        let effective_scope = scope.unwrap_or(MobileScope::MobileStandard);
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::MobilePairIssued {
                request_gen,
                scope: effective_scope,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .issue_mobile_pair_with_loopback(Some(effective_scope), allow_loopback)
                .await
                .map_err(|e| e.to_string());
            let _ = tx
                .send(BackendMsg::MobilePairIssued {
                    request_gen,
                    scope: effective_scope,
                    result: res,
                })
                .await;
        });
    }

    /// Enables or disables Tailscale mobile ingress on the Desk server, issuing a single scoped QR on enable.
    pub fn set_tailscale_enabled(&self, enabled: bool, scope: MobileScope) {
        self.set_tailscale_enabled_with_gen(enabled, scope, 0);
    }

    /// Enables or disables Tailscale mobile ingress tagged with a monotonic request generation.
    pub fn set_tailscale_enabled_with_gen(
        &self,
        enabled: bool,
        scope: MobileScope,
        request_gen: u64,
    ) {
        let op_gen = self.tailscale_op_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let net_gen = self.network_status_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::TailscaleToggled {
                request_gen,
                keep_busy: false,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let op_slot = self.tailscale_op_gen.clone();
        let net_slot = self.network_status_gen.clone();
        self.runtime.spawn(async move {
            let res = if enabled {
                client.enable_tailscale(None).await
            } else {
                client.disable_tailscale().await
            }
            .map_err(|e| e.to_string());
            if op_slot.load(Ordering::Acquire) != op_gen {
                return;
            }
            let should_issue_pair = enabled && res.as_ref().is_ok_and(|status| status.enabled);
            let _ = tx
                .send(BackendMsg::TailscaleToggled {
                    request_gen,
                    keep_busy: should_issue_pair,
                    result: res,
                })
                .await;
            if should_issue_pair {
                let ts_pair_res = client
                    .pair_tailscale(&TailscalePairRequest { label: None, scope })
                    .await
                    .map_err(|e| e.to_string());
                if op_slot.load(Ordering::Acquire) != op_gen {
                    return;
                }
                let _ = tx
                    .send(BackendMsg::TailscalePairIssued {
                        request_gen,
                        result: ts_pair_res,
                    })
                    .await;
            }
            if let Ok(bundle) = fetch_network_bundle(&client).await
                && net_slot.load(Ordering::Acquire) == net_gen
            {
                let _ = tx
                    .send(BackendMsg::NetworkStatusLoaded {
                        request_gen: net_gen,
                        result: Ok(bundle),
                    })
                    .await;
            }
        });
    }

    /// Issues a Tailscale mobile pairing QR code and deep link.
    pub fn issue_tailscale_pair(&self, scope: MobileScope) {
        self.issue_tailscale_pair_with_gen(scope, 0);
    }

    /// Issues a Tailscale mobile pairing QR code and deep link tagged with a monotonic request generation.
    pub fn issue_tailscale_pair_with_gen(&self, scope: MobileScope, request_gen: u64) {
        let op_gen = self.tailscale_op_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let net_gen = self.network_status_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::TailscalePairIssued {
                request_gen,
                result: Err("Nara 서버에 연결되지 않았습니다.".to_string()),
            });
            return;
        };
        let tx = self.ui_tx.clone();
        let op_slot = self.tailscale_op_gen.clone();
        let net_slot = self.network_status_gen.clone();
        self.runtime.spawn(async move {
            let req = TailscalePairRequest { label: None, scope };
            let res = client.pair_tailscale(&req).await.map_err(|e| e.to_string());
            if op_slot.load(Ordering::Acquire) != op_gen {
                return;
            }
            let _ = tx
                .send(BackendMsg::TailscalePairIssued {
                    request_gen,
                    result: res,
                })
                .await;
            if let Ok(bundle) = fetch_network_bundle(&client).await
                && net_slot.load(Ordering::Acquire) == net_gen
            {
                let _ = tx
                    .send(BackendMsg::NetworkStatusLoaded {
                        request_gen: net_gen,
                        result: Ok(bundle),
                    })
                    .await;
            }
        });
    }

    /// Revokes a single paired mobile or remote device and refreshes device list.
    pub fn revoke_network_device(&self, device_id: String) {
        self.network_status_gen.fetch_add(1, Ordering::AcqRel);
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkDeviceRevoked(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.revoke_network_device(&device_id).await {
                Ok(_) => fetch_network_bundle(&client)
                    .await
                    .map(|bundle| ("선택한 기기의 연결을 해제했습니다.".to_string(), bundle)),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::NetworkDeviceRevoked(res)).await;
        });
    }

    /// Revokes all paired mobile and remote devices and refreshes device list.
    pub fn revoke_all_network_devices(&self) {
        self.network_status_gen.fetch_add(1, Ordering::AcqRel);
        let Some(client) = self.client_slot.lock().expect("client").clone() else {
            let _ = self.ui_tx.try_send(BackendMsg::NetworkDeviceRevoked(Err(
                "Nara 서버에 연결되지 않았습니다.".to_string(),
            )));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client.revoke_all_network_devices().await {
                Ok(_) => fetch_network_bundle(&client)
                    .await
                    .map(|bundle| ("모든 연결 기기를 로그아웃했습니다.".to_string(), bundle)),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(BackendMsg::NetworkDeviceRevoked(res)).await;
        });
    }

    /// Manually syncs the unified `INSTRUCTIONS.md` to installed external CLI files.
    pub fn sync_agent_config_to_cli(
        &self,
        project_id: Option<String>,
        targets: Option<Vec<String>>,
    ) {
        let client = self.client_slot.lock().expect("client").clone();
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let res = match client {
                Some(client) => client
                    .sync_agent_config_to_cli(project_id.as_deref(), targets.as_deref())
                    .await
                    .map_err(|err| err.to_string()),
                None => Err("실행 중인 Nara 서버에 연결되어 있지 않습니다.".to_string()),
            };
            let _ = tx
                .send(BackendMsg::AgentConfigCliSynced {
                    project_id,
                    result: res,
                })
                .await;
        });
    }

    #[cfg(all(unix, feature = "test-support"))]
    pub(crate) fn take_realtime(&self) -> Option<RealtimeHandle> {
        self.realtime_slot.lock().expect("realtime slot").take()
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.stop_managed_server_supervisor();
        {
            let mut slot = self.client_slot.lock().expect("client slot");
            self.realtime_gen.fetch_add(1, Ordering::AcqRel);
            if let Some(prev) = slot.take() {
                prev.clear_ws_connection_id();
            }
        }
        self.clear_all_bot_patch_state();
        if let Some((_, _, handle)) = self
            .computer_stream_slot
            .lock()
            .expect("computer stream slot")
            .take()
        {
            handle.abort();
        }
        if let Some(handle) = self.realtime_slot.lock().expect("realtime slot").take() {
            self.runtime.spawn(async move {
                handle.shutdown().await;
            });
        }
        self.shutdown_pool_tunnels();
        self.shutdown_managed_server();
    }
}

impl Drop for BackendController {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.stop_managed_server_supervisor();
        if let Ok(mut guard) = self.computer_stream_slot.lock()
            && let Some((_, _, handle)) = guard.take()
        {
            handle.abort();
        }
        self.shutdown_pool_tunnels();
        self.shutdown_managed_server();
    }
}

fn build_preset_bot_create_request(
    spec: &PresetBotSpec,
    existing_bots: &[BotSummary],
) -> CreateBotRequest {
    let slug = next_available_slug_from_strs(
        &spec.slug_base,
        existing_bots.iter().map(|b| b.slug.as_str()),
    );
    CreateBotRequest {
        slug,
        display_name: spec.display_name.clone(),
        kind: "specialist".to_string(),
        role: spec.role.clone(),
        autonomy_level: 0,
        write_mode: Some(
            crate::add_bot_modal::BotWriteModeChoice::default_for_preset_id(&spec.slug_base)
                .wire_value()
                .to_string(),
        ),
        instructions_md: (!spec.instructions_md.trim().is_empty())
            .then(|| spec.instructions_md.clone()),
        execution_mode: Some(spec.execution_mode.clone()),
        origin_template_id: Some(spec.slug_base.clone()),
        exec_host_id: Some("local".to_string()),
        agent_harness: Some(spec.agent_harness.clone()),
        account_id: None,
        capabilities: None,
        avatar_seed: Some(spec.avatar_seed.clone()),
        subagent_config: None,
    }
}

fn match_preset_bot_summary_id(
    known_bots: &[BotSummary],
    target_display_name: &str,
) -> Option<String> {
    match_existing_bot_id(
        known_bots
            .iter()
            .map(|b| (b.bot_id.as_str(), b.display_name.as_str(), b.state.as_str())),
        target_display_name,
    )
}

async fn ensure_preset_bot(
    client: &DeskClient,
    known_bots: &mut Vec<BotSummary>,
    spec: &PresetBotSpec,
) -> std::result::Result<(String, bool), String> {
    if let Some(existing_id) = match_preset_bot_summary_id(known_bots, &spec.display_name) {
        return Ok((existing_id, false));
    }
    let req = build_preset_bot_create_request(spec, known_bots);
    let created = client.create_bot(&req).await.map_err(|e| e.to_string())?;
    let bot_id = created.bot_id.clone();
    known_bots.push(created);
    Ok((bot_id, true))
}

fn format_qa_request_error(err: &DeskError) -> String {
    match err.api_error_code().as_deref() {
        Some("commit_sha_unavailable") => match err.refusal_message() {
            Some(detail) => format!("서버가 QA 대상 커밋을 확인하지 못했습니다: {detail}"),
            None => "서버가 QA 대상 커밋을 확인하지 못했습니다.".to_string(),
        },
        Some("commit_sha_timeout") => {
            "서버가 프로젝트의 Git HEAD 커밋을 찾는 중 시간이 초과되어 QA 요청을 만들지 못했습니다."
                .to_string()
        }
        Some("commit_sha_resolution_failed") => {
            "서버가 Git을 실행하지 못해 커밋 SHA를 확인하지 못했습니다. 서버의 Git 환경을 확인해 주세요."
                .to_string()
        }
        Some("project_archived") => {
            "보관된 프로젝트라 커밋 SHA를 확인할 수 없어 QA 요청을 만들지 못했습니다.".to_string()
        }
        Some("project_not_found") => {
            "서버에서 프로젝트를 찾을 수 없어 QA 요청을 만들지 못했습니다.".to_string()
        }
        Some("pr_required") => {
            "이 실행에 연결된 PR 커밋이 없어 QA 요청을 만들지 못했습니다.".to_string()
        }
        Some("commit_sha_mismatch") => {
            "PR 커밋 SHA가 일치하지 않아 QA 요청을 만들지 못했습니다.".to_string()
        }
        _ => err
            .refusal_message()
            .unwrap_or_else(|| "QA 요청을 만들지 못했습니다. 잠시 후 다시 시도하세요.".to_string()),
    }
}

async fn submit_qa_request(
    client: &DeskClient,
    active_qa_scope: &Mutex<Option<QaScope>>,
    tx: &async_channel::Sender<BackendMsg>,
    project_id: String,
    af_run: String,
    required_platforms: Vec<QaPlatform>,
) {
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
        commit_sha: None,
        suite_id: "af-mobile-smoke".to_string(),
        required_platforms,
    };
    match client.create_qa_request(&body).await {
        Ok(_) => {
            refresh_qa_requests_after_mutation(client, active_qa_scope, project_id, af_run, tx)
                .await;
            let _ = tx.send(BackendMsg::QaActionResult(Ok(()))).await;
        }
        Err(err) => {
            let _ = tx
                .send(BackendMsg::QaActionResult(Err(format_qa_request_error(
                    &err,
                ))))
                .await;
        }
    }
}

async fn refresh_qa_requests_after_mutation(
    client: &DeskClient,
    active_qa_scope: &Mutex<Option<QaScope>>,
    fallback_project_id: String,
    fallback_af_run: String,
    tx: &async_channel::Sender<BackendMsg>,
) {
    let (scope_pid, scope_run) = active_qa_scope
        .lock()
        .expect("active qa scope")
        .clone()
        .unwrap_or((Some(fallback_project_id), Some(fallback_af_run)));
    let list = client
        .list_qa_requests(scope_pid.as_deref(), scope_run.as_deref())
        .await
        .map_err(|e| e.to_string());
    let _ = tx
        .send(BackendMsg::QaRequestsLoaded {
            project_id: scope_pid,
            af_run: scope_run,
            result: list,
        })
        .await;
}

fn lookup_bot_conversation(
    map: &Arc<Mutex<HashMap<String, String>>>,
    bot_id: &str,
) -> Option<String> {
    map.lock().ok().and_then(|guard| guard.get(bot_id).cloned())
}

fn bot_roster_selection(
    bots: &[BotSummary],
    initial_selection: Option<String>,
    active_bot_slot: &Arc<Mutex<Option<String>>>,
    active_bot_conversations: &Arc<Mutex<HashMap<String, String>>>,
) -> Option<String> {
    if let Ok(mut map) = active_bot_conversations.lock() {
        for bot in bots {
            if let Some(cid) = bot
                .conversation_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                map.insert(bot.bot_id.clone(), cid.to_string());
            }
        }
    }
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
    if *slot == initial_selection {
        *slot = chosen.clone();
    }
    chosen
}

#[derive(Clone)]
pub(crate) struct ConnectionFence {
    client_slot: Arc<Mutex<Option<DeskClient>>>,
    generation: Arc<AtomicU64>,
}

impl ConnectionFence {
    fn run_if_current<R>(&self, connection: u64, f: impl FnOnce() -> R) -> Option<R> {
        let _client = self.client_slot.lock().expect("client slot");
        (self.generation.load(Ordering::Acquire) == connection).then(f)
    }
}

enum BotPromptRoute {
    Action,
    Inline,
    Ticket {
        ticket: crate::bots_pane::BotPromptTicket,
        backend: Arc<BackendController>,
    },
}

impl BotPromptRoute {
    fn reply(&self) -> BotPromptReply {
        match self {
            Self::Action => BotPromptReply::Action,
            Self::Inline => BotPromptReply::Inline,
            Self::Ticket { ticket, .. } => BotPromptReply::Ticket(ticket.request),
        }
    }

    fn expired(&self, cycle: u64) -> bool {
        match self {
            Self::Action | Self::Inline => false,
            Self::Ticket { ticket, backend } => backend
                .client_for_draft_scope(ticket)
                .is_none_or(|active| active.gate().connection_cycle() != cycle),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BotPromptReply {
    Action,
    Inline,
    Ticket(u64),
}

pub(crate) const BOT_SEND_OFFLINE_KO: &str =
    "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.";

async fn bot_send_failure(tx: &ScopedTx, err: &DeskError) -> String {
    if err.is_read_only_device() {
        let _ = tx.send(BackendMsg::BotSendReadOnly).await;
        return crate::bots_pane::READ_ONLY_SEND_NOTICE.to_string();
    }
    match err {
        DeskError::Transport(_) => BOT_SEND_OFFLINE_KO.to_string(),
        _ => err.to_string(),
    }
}

async fn finish_bot_prompt(tx: &ScopedTx, reply: BotPromptReply, result: Result<(), String>) {
    let _ = tx.send(bot_prompt_result(reply, result)).await;
}

fn bot_prompt_result(reply: BotPromptReply, result: Result<(), String>) -> BackendMsg {
    match reply {
        BotPromptReply::Ticket(request) => BackendMsg::BotPromptFinished { request, result },
        BotPromptReply::Inline => BackendMsg::BotPromptResult(result),
        BotPromptReply::Action => BackendMsg::BotsActionResult(result),
    }
}

async fn fetch_and_emit_bots(
    client: &DeskClient,
    active_bot_slot: &Arc<Mutex<Option<String>>>,
    active_bot_conversations: &Arc<Mutex<HashMap<String, String>>>,
    tx: &ScopedTx,
) -> std::result::Result<(), String> {
    if !tx.current() {
        return Ok(());
    }
    let requested_at = Instant::now();
    let initial_selection = active_bot_slot.lock().expect("active bot slot").clone();
    let (status_res, bots_res) = tokio::join!(client.get_bots_status(), client.list_bots());
    if !tx.current() {
        return Ok(());
    }
    let status = status_res.map_err(|e| e.to_string())?;
    let bots = bots_res.map_err(|e| e.to_string())?;

    let Some(target_bot_id) = tx.run_if_current(|| {
        bot_roster_selection(
            &bots,
            initial_selection,
            active_bot_slot,
            active_bot_conversations,
        )
    }) else {
        return Ok(());
    };

    let extra_bot_ids: Vec<String> = bots
        .iter()
        .filter(|b| {
            Some(b.bot_id.as_str()) != target_bot_id.as_deref()
                && ((b.provider_preference.is_none() && b.provider_binding.is_none())
                    || b.instructions_md.is_none())
        })
        .map(|b| b.bot_id.clone())
        .collect();

    let _ = tx
        .send(BackendMsg::BotsLoaded {
            connection: tx.connection(),
            estop: status.estop,
            bots,
            requested_at,
        })
        .await;

    if !tx.current() {
        return Ok(());
    }
    spawn_missing_bot_detail_fetch(client, tx, extra_bot_ids, requested_at);

    if let Ok(cards) = client.list_bot_approvals().await {
        let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
    }

    if let Some(bot_id) = target_bot_id
        && tx.current()
    {
        let target_conv = lookup_bot_conversation(active_bot_conversations, &bot_id);
        let result = fetch_and_emit_bot_scope(client, &bot_id, target_conv.as_deref(), tx).await;
        if tx.current() {
            result?;
        }
    }
    Ok(())
}

async fn fetch_and_emit_bots_summary(
    client: &DeskClient,
    tx: &ScopedTx,
) -> std::result::Result<(), String> {
    if !tx.current() {
        return Ok(());
    }
    let requested_at = Instant::now();
    let (status_res, bots_res) = tokio::join!(client.get_bots_status(), client.list_bots());
    if !tx.current() {
        return Ok(());
    }
    let status = status_res.map_err(|e| e.to_string())?;
    let bots = bots_res.map_err(|e| e.to_string())?;
    let missing_detail_ids: Vec<String> = bots
        .iter()
        .filter(|b| b.instructions_md.is_none())
        .map(|b| b.bot_id.clone())
        .collect();
    let _ = tx
        .send(BackendMsg::BotsLoaded {
            connection: tx.connection(),
            estop: status.estop,
            bots,
            requested_at,
        })
        .await;
    if !tx.current() {
        return Ok(());
    }
    spawn_missing_bot_detail_fetch(client, tx, missing_detail_ids, requested_at);
    if let Ok(cards) = client.list_bot_approvals().await {
        let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
    }
    Ok(())
}

fn spawn_missing_bot_detail_fetch(
    client: &DeskClient,
    tx: &ScopedTx,
    bot_ids: Vec<String>,
    requested_at: Instant,
) {
    if bot_ids.is_empty() {
        return;
    }
    let client_details = client.clone();
    let tx_details = tx.clone();
    tokio::spawn(async move {
        let mut join_set = tokio::task::JoinSet::new();
        for bid in bot_ids {
            let c = client_details.clone();
            join_set.spawn(async move {
                let detail = c.get_bot_detail(&bid).await.ok()?;
                Some((
                    bid,
                    detail.provider_preference,
                    detail.provider_binding,
                    detail.instructions_md,
                    detail.execution_mode.or(detail.bot.execution_mode),
                ))
            });
        }
        let mut prefs = Vec::new();
        let mut snapshots = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some((bid, pref, binding, instructions_md, execution_mode))) = res {
                prefs.push((bid.clone(), pref, binding));
                snapshots.push((bid, instructions_md, execution_mode));
            }
        }
        if !prefs.is_empty() {
            let _ = tx_details
                .send(BackendMsg::BotModelPreferencesLoaded {
                    prefs,
                    requested_at,
                })
                .await;
        }
        if !snapshots.is_empty() {
            let _ = tx_details
                .send(BackendMsg::BotInstructionsSnapshotsLoaded {
                    snapshots,
                    requested_at,
                })
                .await;
        }
    });
}

async fn fetch_network_bundle(
    client: &DeskClient,
) -> std::result::Result<NetworkStateBundle, String> {
    let (network_res, tailscale_res, vpn_probe_res) = tokio::join!(
        client.get_network_status(),
        client.get_tailscale_status(),
        client.probe_tailscale_vpn(),
    );
    let network = network_res.map_err(|e| e.to_string())?;
    let (tailscale, tailscale_error) = match tailscale_res {
        Ok(ts) => (Some(ts), None),
        Err(err) => (None, Some(err.to_string())),
    };
    let vpn_probe = vpn_probe_res.ok();
    Ok(NetworkStateBundle {
        network,
        tailscale,
        tailscale_error,
        vpn_probe,
    })
}

async fn fetch_and_emit_connectors(
    client: &DeskClient,
    tx: &ScopedTx,
) -> std::result::Result<(), String> {
    let res = client
        .list_unified_connectors()
        .await
        .map_err(|e| format_refusal_or_fallback(&e, "연결 목록을 불러오지 못했습니다"));
    let _ = tx.send(BackendMsg::ConnectorsLoaded(res.clone())).await;
    res.map(|_| ())
}

async fn fetch_and_emit_bot_messages(
    client: &DeskClient,
    bot_id: &str,
    conversation_id: Option<String>,
    request_generation: Option<u64>,
    tx: &ScopedTx,
) {
    let requested_at = Instant::now();
    match client
        .list_bot_messages_page(bot_id, conversation_id.as_deref(), None, 40)
        .await
    {
        Ok(page) => {
            let _ = tx
                .send(BackendMsg::BotMessagesPageLoaded {
                    bot_id: bot_id.to_string(),
                    requested_conversation_id: conversation_id,
                    request_generation,
                    before_seq: None,
                    requested_at,
                    result: Ok(Box::new(page)),
                })
                .await;
        }
        Err(_) => {
            if tx.current()
                && let Ok(messages) = client.list_bot_messages(bot_id).await
            {
                let _ = tx
                    .send(BackendMsg::BotMessagesLoaded {
                        bot_id: bot_id.to_string(),
                        requested_conversation_id: conversation_id,
                        request_generation,
                        messages,
                        requested_at,
                    })
                    .await;
            }
        }
    }
}

async fn fetch_and_emit_bot_scope(
    client: &DeskClient,
    bot_id: &str,
    conversation_id: Option<&str>,
    tx: &ScopedTx,
) -> std::result::Result<(), String> {
    if !tx.current() {
        return Ok(());
    }
    let requested_at = Instant::now();
    let requested_conversation_id = conversation_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (
        runs_res,
        (),
        genui_res,
        detail_res,
        workflows_res,
        wf_runs_res,
        bindings_res,
        approvals_res,
        integrations_res,
        automations_res,
        mcp_preview_res,
        skills_res,
    ) = tokio::join!(
        client.list_bot_runs(bot_id),
        fetch_and_emit_bot_messages(client, bot_id, requested_conversation_id, None, tx),
        client.list_bot_genui(bot_id),
        client.get_bot_detail(bot_id),
        client.list_bot_workflows(bot_id),
        client.list_workflow_runs(),
        client.list_bot_channel_bindings(bot_id),
        client.list_bot_approvals(),
        client.get_bot_integrations(bot_id),
        client.list_automations_filtered(None, Some(bot_id)),
        client.preview_mcp_servers(None, Some(bot_id)),
        client.list_bot_skills(bot_id),
    );
    if !tx.current() {
        return Ok(());
    }
    let runs = runs_res.map_err(|e| e.to_string())?;
    let genui_blocks = genui_res.unwrap_or_default();
    let detail_loaded = detail_res.is_ok();
    let (routines, provider_preference, provider_binding, subagent_config, settings, tone_file) =
        if let Ok(detail) = detail_res {
            let _ = tx
                .send(BackendMsg::BotBrowserCapabilities {
                    bot_id: bot_id.to_string(),
                    capabilities: detail.capabilities,
                })
                .await;
            let resolved_subagent = detail
                .subagent_config
                .clone()
                .or_else(|| detail.bot.subagent_config.clone());
            (
                detail.routines,
                detail.provider_preference,
                detail.provider_binding,
                resolved_subagent,
                Some(BotChatSettings {
                    execution_mode: detail.execution_mode.or(detail.bot.execution_mode),
                    instructions_md: detail.instructions_md,
                }),
                detail.tone_file,
            )
        } else {
            (Vec::new(), None, None, None, None, None)
        };
    let workflows = workflows_res.unwrap_or_default();
    let workflow_runs = wf_runs_res
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.bot_id == bot_id)
        .collect();
    let bindings = bindings_res.unwrap_or_default();
    let integrations = integrations_res
        .map(|resp| resp.merged_entries())
        .unwrap_or_default();
    let automations = automations_res.unwrap_or_default();
    let skills = skills_res.unwrap_or_default();
    let _ = tx
        .send(BackendMsg::BotScopeLoaded {
            bot_id: bot_id.to_string(),
            runs,
            genui_blocks,
            routines,
            workflows,
            workflow_runs,
            detail_loaded,
            settings,
            requested_at,
            provider_preference,
            provider_binding,
            subagent_config,
            integrations,
            automations,
            skills,
            tone_file,
        })
        .await;
    let _ = tx
        .send(BackendMsg::McpPreviewLoaded {
            project_id: None,
            bot_id: Some(bot_id.to_string()),
            servers: mcp_preview_res.map(|r| r.servers).unwrap_or_default(),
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

fn is_valid_localhost_subdomain_host(host: &str) -> bool {
    let Some(label) = host.strip_suffix(".localhost") else {
        return false;
    };
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn is_allowed_local_browser_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some(after_scheme) = trimmed.strip_prefix("http://") else {
        return false;
    };
    let authority = match after_scheme.find(['/', '?', '#']) {
        Some(idx) => &after_scheme[..idx],
        None => after_scheme,
    };
    if authority.contains(['@', '\\']) {
        return false;
    }
    let Some((host, port_str)) = authority.split_once(':') else {
        return false;
    };
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if !matches!(port_str.parse::<u16>(), Ok(port) if port > 0) {
        return false;
    }
    let lower_host = host.to_ascii_lowercase();
    lower_host == "127.0.0.1"
        || lower_host == "localhost"
        || is_valid_localhost_subdomain_host(&lower_host)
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
    static JITTER_SEED_COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seq = JITTER_SEED_COUNTER.fetch_add(1, Ordering::Relaxed);
    nanos ^ (u64::from(std::process::id()) << 32) ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)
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

fn format_start_session_error(err: &DeskError) -> String {
    if let Some(reason) = err.refusal_message() {
        return reason;
    }
    if err.is_read_only_device() {
        return "이 기기에서는 새 대화를 시작할 권한이 없어요.".to_string();
    }
    match err {
        DeskError::HttpStatus { status, .. } => {
            format!("새 대화를 시작하지 못했어요 (HTTP {status}).")
        }
        _ => err.to_string(),
    }
}

const HOST_RESUME_NO_ANSWER: &str =
    "서버의 답을 받지 못했어요. 연결을 확인하고, 아직 멈춰 있으면 다시 눌러 주세요.";

fn format_host_resume_error(err: &DeskError) -> String {
    if matches!(err, DeskError::Transport(_) | DeskError::SessionRevoked) {
        return HOST_RESUME_NO_ANSWER.into();
    }
    match err.api_error_code().as_deref() {
        Some("host_resume_forbidden") => {
            "이미 다시 시작하는 중이거나 멈춰 있지 않아요. 잠시 뒤 상태를 확인해 주세요.".into()
        }
        Some("host_resume_unavailable") => {
            "이 서버는 앱에서 다시 시작할 수 없어요. 서버가 있는 컴퓨터에서 다시 시작해 주세요."
                .into()
        }
        Some("host_resume_failed") => {
            "다시 시작하는 명령이 실패했어요. 서버가 있는 컴퓨터를 확인하고 다시 눌러 주세요."
                .into()
        }
        _ => match err {
            DeskError::HttpStatus { status, .. } => {
                format!("다시 시작하지 못했어요. 서버가 {status}번 오류로 답했어요.")
            }
            _ => HOST_RESUME_NO_ANSWER.into(),
        },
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

/// Maps automation/schedule API errors (including `invalid_datetime`) to plain Korean validation copy.
pub fn format_automation_api_error_ko(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("invalid_datetime") {
                return "올바른 날짜 또는 시간 형식이 아닙니다. 실존하는 날짜와 00:00~23:59 범위의 시각을 입력해 주세요."
                    .to_string();
            }
            if lower.contains("host_boot_hold") {
                return "호스트 재개 대기 중에는 스케줄을 변경하거나 실행할 수 없습니다."
                    .to_string();
            }
            format!("예약 설정 요청을 처리하지 못했습니다 (HTTP {status}).")
        }
        DeskError::InvalidConfig(_) => "입력한 예약 설정 값을 확인해 주세요.".to_string(),
        _ => "예약 설정 요청을 처리하지 못했습니다.".to_string(),
    }
}

pub(crate) fn format_vault_warnings(warnings: &[desk_protocol::McpVaultWarning]) -> Option<String> {
    if warnings.is_empty() {
        return None;
    }
    let joined = warnings
        .iter()
        .map(|w| w.message.as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    Some(format!(
        "비밀 값이 메모리 전용으로 저장되었습니다 (재시작 시 재입력 필요): {joined}"
    ))
}

pub(crate) fn format_refusal_or_fallback(err: &DeskError, fallback: &str) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, .. } => {
            if err.is_host_boot_hold() {
                return "호스트 재개 대기 중에는 이 작업을 실행할 수 없습니다.".to_string();
            }
            if let Some(code) = err.api_error_code()
                && let Some(label) = connector_error_code_ko(&code)
            {
                return label.to_string();
            }
            format!("{fallback} (HTTP {status}).")
        }
        _ => format!("{fallback}."),
    }
}

fn connector_error_code_ko(code: &str) -> Option<&'static str> {
    match code {
        "vault_write_failed" => Some(
            "비밀 값 파일을 바꾸지 못해 저장하지 않았어요. 열쇠 보관함 잠금과 파일 권한을 확인하고 다시 저장해 주세요.",
        ),
        "protected_storage_unavailable" => Some(
            "열쇠 보관함에 저장하거나 읽지 못했어요. 보관함이 잠겼으면 풀고 다시 시도해 주세요.",
        ),
        "invalid_connector_id" => {
            Some("연결 식별자가 올바르지 않아요. 입력 내용을 확인하고 다시 시도해 주세요.")
        }
        "invalid_body" => {
            Some("요청 형식이 올바르지 않아요. 입력 내용을 확인하고 다시 시도해 주세요.")
        }
        "invalid_secrets" => Some("입력한 인증 정보를 확인하고 다시 시도해 주세요."),
        "invalid_persistence_mode" => Some("인증 정보 저장 방식 설정을 확인해 주세요."),
        "invalid_owner_only_chat" => Some("소유자 전용 대화 설정을 확인해 주세요."),
        "invalid_allowlist" => Some("허용 발신자 목록 형식을 확인해 주세요."),
        "invalid_input" => Some("입력 값을 확인하고 다시 시도해 주세요."),
        "invalid_oauth_input" => Some("로그인 설정을 확인하고 다시 시도해 주세요."),
        "oauth_state_expired" | "invalid_oauth_state" | "oauth_state_mismatch" => {
            Some("인증 시간이 만료됐거나 상태가 일치하지 않으니 처음부터 다시 연결해 주세요.")
        }
        "oauth_client_not_configured" => {
            Some("OAuth 클라이언트 설정이 없어 연결을 시작할 수 없습니다.")
        }
        "oauth_token_exchange_failed" => {
            Some("OAuth 토큰 교환에 실패했습니다. 다시 시도해 주세요.")
        }
        "invalid_redirect_url" => Some("허용되지 않은 리디렉션 주소입니다."),
        "connector_credentials_missing" => Some("연결 인증 정보가 없어 동기화할 수 없습니다."),
        "intent_mismatch_or_expired" => {
            Some("설치 확인 요청이 만료됐거나 일치하지 않습니다. 다시 시도해 주세요.")
        }
        "connector_not_found" => {
            Some("연결 정보를 찾을 수 없어요. 목록을 새로고침한 뒤 다시 시도해 주세요.")
        }
        "binding_not_found" => {
            Some("봇 채널 연결 정보를 찾을 수 없어요. 목록을 새로고침한 뒤 다시 시도해 주세요.")
        }
        "estop_active" => Some("전체 정지 상태에서는 이 작업을 실행할 수 없습니다."),
        "host_boot_hold" => Some("호스트 재개 대기 중에는 이 작업을 실행할 수 없습니다."),
        "direct_api_owner_only_chat_required" => {
            Some("직접 API 봇은 소유자 전용 대화를 켜야 외부 채널에 연결할 수 있습니다.")
        }
        "subscription_owner_only_required" => {
            Some("구독 로그인 봇은 소유자 전용 대화를 켜야 외부 채널에 연결할 수 있습니다.")
        }
        "forbidden" => Some("이 작업을 실행할 권한이 없어요."),
        "unauthorized" => Some("인증 상태를 확인한 뒤 다시 연결해 주세요."),
        "owner_confirmation_required" => Some("소유자 확인(confirmedByOwner) 체크가 필요합니다."),
        "local_confirmation_required" => {
            Some("직접 추가 및 OAuth 자격 증명 저장은 로컬 소유자 세션에서만 가능합니다.")
        }
        "invalid_install_id" => {
            Some("설치 ID는 영문 소문자·숫자·하이픈만 사용할 수 있습니다 (2~63자).")
        }
        "invalid_spec" => Some("MCP 설정 형식이 올바르지 않습니다."),
        "invalid_command" => Some("실행 명령에 공백이나 셸 특수문자를 넣을 수 없습니다."),
        "invalid_arg" => Some("실행 인자에 허용되지 않은 문자가 포함되어 있습니다."),
        "invalid_url" => Some("서버 URL이 안전 검사를 통과하지 못했습니다."),
        "invalid_transport" => Some("지원하지 않는 MCP 전송 방식입니다."),
        "mcp_oauth_reauth_required" => {
            Some("OAuth 재인증이 필요합니다. 토큰을 다시 등록해 주세요.")
        }
        "mcp_oauth_key_changed" => {
            Some("갱신 중 OAuth 자격 증명이 변경되었습니다. 최신 상태로 다시 시도해 주세요.")
        }
        "mcp_oauth_invalid_token_endpoint" => {
            Some("유효하지 않은 OAuth 토큰 엔드포인트 주소입니다.")
        }
        "mcp_oauth_invalid_payload" => Some("OAuth 토큰 입력 형식을 확인해 주세요."),
        "mcp_oauth_transport_mismatch" => {
            Some("OAuth는 원격 HTTP/SSE MCP 서버에서만 사용할 수 있습니다.")
        }
        "mcp_oauth_not_configured" => Some("등록된 OAuth 자격 증명이 없습니다."),
        "mcp_oauth_refresh_failed" => Some("OAuth 토큰 갱신에 실패했습니다."),
        "mcp_oauth_vault_unavailable" => {
            Some("서버 Vault를 사용할 수 없어 OAuth 토큰을 저장하지 못했습니다.")
        }
        _ => None,
    }
}

pub(crate) fn format_bot_channel_binding_error_ko(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            if lower.contains("direct_api_owner_only_chat_required") {
                return "직접 API 봇은 소유자 전용 대화를 켜야 외부 채널에 연결할 수 있습니다."
                    .to_string();
            }
            if lower.contains("subscription_owner_only_required") {
                return "구독 로그인 봇은 소유자 전용 대화를 켜야 외부 채널에 연결할 수 있습니다."
                    .to_string();
            }
            if lower.contains("estop_active") {
                return "전체 정지 상태에서는 채널 연결을 변경할 수 없습니다.".to_string();
            }
            if lower.contains("host_boot_hold") {
                return "호스트 재개 대기 중에는 채널 연결을 변경할 수 없습니다.".to_string();
            }
            if let Some(code) = err.api_error_code()
                && let Some(label) = connector_error_code_ko(&code)
            {
                return label.to_string();
            }
            format!("채널 연결을 저장하지 못했습니다 (HTTP {status}).")
        }
        _ => "채널 연결을 저장하지 못했습니다.".to_string(),
    }
}

fn extract_http_error_code(message: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(message).ok()?;
    let code = parsed
        .get("code")
        .or_else(|| parsed.pointer("/error/code"))
        .and_then(serde_json::Value::as_str)?;
    let trimmed = code.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_ascii_lowercase())
    }
}

fn map_work_item_error_code_ko(code: &str) -> Option<&'static str> {
    match code {
        "session_archived" => Some("보관된 대화에서는 작업 항목을 변경할 수 없습니다."),
        "work_item_not_found" => {
            Some("작업 항목을 찾을 수 없습니다. 목록을 새로 불러온 뒤 다시 시도해 주세요.")
        }
        "work_item_limit_exceeded" => Some("이 대화의 작업 항목 수 상한을 초과했습니다."),
        "work_item_revision_conflict" => Some(
            "다른 기기나 AI가 먼저 이 할 일을 바꿨어요. 최신 목록을 다시 불러왔으니 확인한 뒤 다시 눌러 주세요.",
        ),
        "work_item_human_protected" => {
            Some("사람이 고정하거나 수정해서 보호된 할 일이에요. 직접 확인한 뒤 바꿔 주세요.")
        }
        "work_item_unmet_dependencies" => {
            Some("먼저 끝내야 할 할 일이 남아 있어서 완료할 수 없어요.")
        }
        "work_item_terminal_revival_blocked" => {
            Some("이미 끝났거나 제외된 할 일이에요. 다시 열 수 없어요.")
        }
        "work_item_idempotency_conflict" => {
            Some("같은 요청 번호로 다른 내용을 보냈어요. 입력 내용을 확인하고 다시 시도해 주세요.")
        }
        "provider_checklist_not_completion_evidence" => {
            Some("AI가 대화에 적은 목록은 완료 근거로 쓸 수 없어요.")
        }
        "invalid_work_item_title" => Some("할 일 제목을 입력해 주세요."),
        "evidence_required_for_completion" => Some("완료 확인에는 완료 근거가 필요합니다."),
        "invalid_work_item_evidence_too_long" => {
            Some("완료 근거가 허용 길이를 초과했습니다. 더 짧게 입력해 주세요.")
        }
        "invalid_work_item_title_too_long" | "invalid_work_item_constraint_too_long" => {
            Some("작업 항목 입력 길이가 허용 범위를 초과했습니다.")
        }
        "invalid_work_item_status" | "mcp_user_only_status" | "mcp_terminal_status_locked" => {
            Some("요청한 작업 상태로 변경할 수 없습니다.")
        }
        "estop_active" => Some("전체 정지 상태에서는 작업 항목을 변경할 수 없습니다."),
        "host_boot_hold" => Some("호스트 재개 대기 중에는 작업 항목을 변경할 수 없습니다."),
        _ => None,
    }
}

fn work_item_disconnected_error() -> WorkItemOpError {
    WorkItemOpError {
        message: "서버와 연결되지 않았습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요."
            .to_string(),
        code: None,
        is_revision_conflict: false,
        is_read_only_device: false,
    }
}

pub(crate) fn build_work_item_op_error(err: &DeskError) -> WorkItemOpError {
    let code = err.api_error_code().map(|c| c.to_ascii_lowercase());
    let is_revision_conflict = matches!(err, DeskError::HttpStatus { status: 409, .. })
        && code.as_deref() == Some("work_item_revision_conflict");
    WorkItemOpError {
        message: format_work_item_error_ko(err),
        code,
        is_revision_conflict,
        is_read_only_device: err.is_read_only_device(),
    }
}

pub(crate) fn format_work_item_error_ko(err: &DeskError) -> String {
    if err.is_read_only_device() {
        return "이 기기는 읽기 전용이라 할 일을 넣거나 바꿀 수 없어요.".to_string();
    }
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            if let Some(code) = extract_http_error_code(message) {
                if let Some(mapped) = map_work_item_error_code_ko(&code) {
                    return mapped.to_string();
                }
                if code.ends_with("_too_long") {
                    return "작업 항목 입력 길이가 허용 범위를 초과했습니다.".to_string();
                }
            } else {
                let lower = message.to_ascii_lowercase();
                for token in [
                    "work_item_revision_conflict",
                    "work_item_human_protected",
                    "work_item_unmet_dependencies",
                    "work_item_terminal_revival_blocked",
                    "work_item_idempotency_conflict",
                    "provider_checklist_not_completion_evidence",
                    "invalid_work_item_title",
                    "evidence_required_for_completion",
                    "invalid_work_item_evidence_too_long",
                    "invalid_work_item_title_too_long",
                    "invalid_work_item_constraint_too_long",
                    "work_item_limit_exceeded",
                    "session_archived",
                    "work_item_not_found",
                    "invalid_work_item_status",
                    "mcp_user_only_status",
                    "mcp_terminal_status_locked",
                    "estop_active",
                    "host_boot_hold",
                ] {
                    if lower.contains(token)
                        && let Some(mapped) = map_work_item_error_code_ko(token)
                    {
                        return mapped.to_string();
                    }
                }
                if lower.contains("requires a fresh, non-empty evidenceref") {
                    return "완료 확인에는 완료 근거가 필요합니다.".to_string();
                }
            }
            if *status == 404 {
                return "작업 항목을 찾을 수 없습니다. 목록을 새로 불러온 뒤 다시 시도해 주세요."
                    .to_string();
            }
            if *status == 403 {
                return "이 세션의 작업 항목을 변경할 권한이 없습니다.".to_string();
            }
            format!("작업 항목을 변경하지 못했습니다 (HTTP {status}).")
        }
        DeskError::Protocol(_) | DeskError::Decode(_) => {
            "서버 응답 형식이 올바르지 않아 작업 목록을 반영하지 못했습니다.".to_string()
        }
        _ => "작업 항목을 변경하지 못했습니다.".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectRemoveFailure {
    Blocked(ProjectRemoveBlocker),
    Message(String),
}

fn format_project_delete_error(err: &DeskError) -> String {
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, message } => {
            if let Some(blocker) = parse_project_remove_http_blocker(message) {
                return blocker.message;
            }
            if let Some(msg) = desk_protocol::project_busy_error_message_ko(message) {
                return msg.to_string();
            }
            format!("프로젝트를 삭제하지 못했습니다 (HTTP {status}).")
        }
        DeskError::InvalidConfig(_) => "올바른 프로젝트 ID가 아닙니다.".to_string(),
        _ => "프로젝트를 삭제하지 못했습니다.".to_string(),
    }
}

#[cfg(test)]
async fn execute_remove_project(
    client: &DeskClient,
    project_id: &str,
    is_af_managed: bool,
) -> Result<(), String> {
    execute_remove_project_with_options(client, project_id, is_af_managed, false)
        .await
        .map_err(|failure| match failure {
            ProjectRemoveFailure::Blocked(blocker) => blocker.message,
            ProjectRemoveFailure::Message(msg) => msg,
        })
}

async fn execute_remove_project_with_options(
    client: &DeskClient,
    project_id: &str,
    is_af_managed: bool,
    force_cleanup: bool,
) -> Result<(), ProjectRemoveFailure> {
    if is_af_managed {
        match client
            .remove_af_project_with_options(project_id, force_cleanup)
            .await
        {
            Ok(op) => {
                if let Some(blocker) = classify_project_remove_blocker(&op) {
                    return Err(ProjectRemoveFailure::Blocked(blocker));
                }
                match classify_project_remove_op(&op) {
                    AfProjectRemoveOutcome::Removed => Ok(()),
                    AfProjectRemoveOutcome::Busy(msg) => Err(ProjectRemoveFailure::Message(msg)),
                    AfProjectRemoveOutcome::NotRegistered => {
                        client.delete_project(project_id).await.map_err(|err| {
                            ProjectRemoveFailure::Message(format_project_delete_error(&err))
                        })
                    }
                    AfProjectRemoveOutcome::Failed(msg) => Err(ProjectRemoveFailure::Message(msg)),
                }
            }
            Err(DeskError::HttpStatus {
                status: 404 | 405 | 501 | 503,
                ..
            }) => client
                .delete_project(project_id)
                .await
                .map_err(|err| ProjectRemoveFailure::Message(format_project_delete_error(&err))),
            Err(DeskError::HttpStatus {
                status: _,
                ref message,
            }) => {
                if let Some(blocker) = parse_project_remove_http_blocker(message) {
                    return Err(ProjectRemoveFailure::Blocked(blocker));
                }
                Err(ProjectRemoveFailure::Message(format_project_delete_error(
                    &DeskError::HttpStatus {
                        status: 409,
                        message: message.clone(),
                    },
                )))
            }
            Err(err) => Err(ProjectRemoveFailure::Message(format_project_delete_error(
                &err,
            ))),
        }
    } else {
        match client.delete_project(project_id).await {
            Ok(()) => Ok(()),
            Err(DeskError::HttpStatus {
                status: 409,
                ref message,
            }) if message.to_ascii_lowercase().contains("af_project_managed") => {
                match client
                    .remove_af_project_with_options(project_id, force_cleanup)
                    .await
                {
                    Ok(op) => {
                        if let Some(blocker) = classify_project_remove_blocker(&op) {
                            return Err(ProjectRemoveFailure::Blocked(blocker));
                        }
                        match classify_project_remove_op(&op) {
                            AfProjectRemoveOutcome::Removed => Ok(()),
                            AfProjectRemoveOutcome::Busy(msg)
                            | AfProjectRemoveOutcome::Failed(msg) => {
                                Err(ProjectRemoveFailure::Message(msg))
                            }
                            AfProjectRemoveOutcome::NotRegistered => {
                                Err(ProjectRemoveFailure::Message(
                                    "프로젝트를 찾을 수 없습니다.".to_string(),
                                ))
                            }
                        }
                    }
                    Err(DeskError::HttpStatus {
                        status,
                        ref message,
                    }) => {
                        if let Some(blocker) = parse_project_remove_http_blocker(message) {
                            return Err(ProjectRemoveFailure::Blocked(blocker));
                        }
                        Err(ProjectRemoveFailure::Message(format_project_delete_error(
                            &DeskError::HttpStatus {
                                status,
                                message: message.clone(),
                            },
                        )))
                    }
                    Err(err) => Err(ProjectRemoveFailure::Message(format_project_delete_error(
                        &err,
                    ))),
                }
            }
            Err(err) => Err(ProjectRemoveFailure::Message(format_project_delete_error(
                &err,
            ))),
        }
    }
}

async fn execute_add_project(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
    scope: Option<(&AtomicU64, u64)>,
    source: AddProjectSource,
) -> Result<AddedProjectOutcome, Box<ProjectAddFailure>> {
    let path = match source {
        AddProjectSource::EmptyProject {
            name,
            parent_dir,
            project_mode,
        } => {
            match client
                .create_empty_project_with_mode(
                    &name,
                    parent_dir.as_deref(),
                    project_mode.as_deref(),
                )
                .await
            {
                Ok(project_ref) => {
                    let _ = fetch_and_emit_snapshot(client, rt_slot, tx, scope, false).await;
                    return Ok(AddedProjectOutcome {
                        id: project_ref.as_ref().map(|p| p.id.clone()),
                        created_path: project_ref.map(|p| p.path).filter(|p| !p.trim().is_empty()),
                    });
                }
                Err(err) => {
                    return Err(
                        resolve_empty_project_failure(client, rt_slot, tx, scope, err).await,
                    );
                }
            }
        }
        AddProjectSource::LocalFolder(path) => path,
        AddProjectSource::GitClone(url) => client
            .clone_project(&url)
            .await
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?,
        AddProjectSource::CleanupV1AndAdd(path) => {
            client.install_remove_v1_registrations(&path).await?;
            path
        }
    };
    let project_id = client.add_project_by_path_detailed(&path).await?;
    let _ = fetch_and_emit_snapshot(client, rt_slot, tx, scope, false).await;
    Ok(AddedProjectOutcome {
        id: project_id,
        created_path: None,
    })
}

fn extract_error_message(raw_detail: Option<&str>) -> Option<String> {
    let raw = raw_detail?;
    let val: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    val.get("error")
        .and_then(|e| e.get("message"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn find_existing_empty_project<'a>(
    projects: &'a [desk_protocol::Project],
    raw_detail: Option<&str>,
) -> Option<&'a desk_protocol::Project> {
    let message = extract_error_message(raw_detail)?;
    let hint = message
        .split_once(": ")
        .map(|(_, path)| path.trim().trim_end_matches('/'))
        .filter(|path| !path.is_empty() && path.starts_with('/'))?;
    projects
        .iter()
        .find(|project| project.archived_at.is_none() && project.path.trim_end_matches('/') == hint)
}

async fn resolve_empty_project_failure(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
    scope: Option<(&AtomicU64, u64)>,
    mut err: Box<ProjectAddFailure>,
) -> Box<ProjectAddFailure> {
    if err.api_error_code().as_deref() != Some("project_folder_exists") {
        return err;
    }
    let server_message = extract_error_message(err.raw_detail.as_deref());
    let Some(projects) = fetch_and_emit_snapshot(client, rt_slot, tx, scope, true).await else {
        let guidance =
            "다른 이름을 쓰거나, 연결이 돌아오면 이미 만들어졌는지 프로젝트 목록을 확인해 주세요.";
        err.guidance_ko = Some(match server_message {
            Some(msg) => format!("{msg}\n{guidance}"),
            None => guidance.to_string(),
        });
        return err;
    };
    if let Some(found) = find_existing_empty_project(&projects, err.raw_detail.as_deref()) {
        err.summary_ko = "이 이름의 프로젝트가 이미 목록에 있어요.".to_string();
        let guidance = format!(
            "{} ({}) — 취소로 닫고 목록에서 열거나, 다른 이름으로 만들어 주세요.",
            found.name, found.path
        );
        err.guidance_ko = Some(match server_message {
            Some(msg) => format!("{msg}\n{guidance}"),
            None => guidance,
        });
    } else {
        err.summary_ko = "같은 이름의 폴더가 이미 있어요.".to_string();
        let guidance =
            "다른 이름을 써 주세요. 이 이름의 폴더는 있지만 프로젝트 목록에는 아직 없어요.";
        err.guidance_ko = Some(match server_message {
            Some(msg) => format!("{msg}\n{guidance}"),
            None => guidance.to_string(),
        });
    }
    err
}

static PENDING_MODEL_POLL_ACTIVE: AtomicBool = AtomicBool::new(false);

async fn patch_session_model(
    client: &DeskClient,
    session_id: &str,
    request: &UpdateSessionRequest,
    expected_idle_provider: Option<&str>,
    registry: &desk_protocol::ProviderRegistry,
) -> Result<desk_protocol::Session, String> {
    if let Some(expected) = expected_idle_provider {
        let current = client
            .get_session_snapshot(session_id, Some(1))
            .await
            .map_err(|err| err.to_string())?
            .session;
        if current.status != SessionStatus::Idle || current.archived_at.is_some() {
            return Err("이 대화가 모델을 전환할 수 있는 상태가 아닙니다.".into());
        }
        if !crate::normalize_session_provider_id(registry, &current.provider)
            .eq_ignore_ascii_case(&crate::normalize_session_provider_id(registry, expected))
        {
            return Err("이미 이 대화의 프로바이더가 변경됐습니다.".into());
        }
    }
    client
        .update_session(session_id, request)
        .await
        .map_err(|err| err.to_string())
}

async fn refresh_snapshot_and_emit(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
) {
    let _ = fetch_and_emit_snapshot(client, rt_slot, tx, None, false).await;
}

async fn refresh_resolved_inbox_and_emit(
    client: &DeskClient,
    generation: u64,
    request_seq: u64,
    tx: &async_channel::Sender<BackendMsg>,
) {
    let result = client
        .list_resolved_inbox(50)
        .await
        .map_err(|err| err.to_string());
    let _ = tx
        .send(BackendMsg::ResolvedInboxLoaded {
            generation,
            request_seq,
            result,
        })
        .await;
}

pub(crate) async fn refresh_connection_snapshot(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
    scope: Option<(&AtomicU64, u64)>,
) -> bool {
    fetch_and_emit_snapshot(client, rt_slot, tx, scope, false)
        .await
        .is_some()
}

async fn fetch_and_emit_snapshot(
    client: &DeskClient,
    rt_slot: &Arc<Mutex<Option<RealtimeHandle>>>,
    tx: &async_channel::Sender<BackendMsg>,
    scope: Option<(&AtomicU64, u64)>,
    capture_projects: bool,
) -> Option<Vec<desk_protocol::Project>> {
    let fetch_epoch = {
        let guard = rt_slot.lock().expect("realtime slot");
        guard
            .as_ref()
            .filter(|handle| handle.same_connection(client.gate()))
            .map(RealtimeHandle::begin_snapshot_fetch)
    };
    let snap = client.get_snapshot().await.ok()?;
    let captured_projects = if capture_projects {
        snap.projects.clone()
    } else {
        Vec::new()
    };
    let next_state = {
        let guard = rt_slot.lock().expect("realtime slot");
        if scope.is_some_and(|(current, expected)| current.load(Ordering::Acquire) != expected) {
            return None;
        }
        if let Some(handle) = guard.as_ref() {
            if handle.same_connection(client.gate()) {
                match fetch_epoch {
                    Some(epoch) => handle.replace_snapshot_for_epoch(epoch, snap),
                    None => handle.replace_snapshot(snap),
                }
            } else {
                return None;
            }
        } else {
            let inbox = snap.inbox.clone();
            let seq = snap.seq;
            DeskState {
                snapshot: Some(snap),
                inbox,
                last_seq: seq,
                connection: ConnectionState::Open,
                resync_count: 0,
                last_error: None,
            }
        }
    };
    let state = Box::new(next_state);
    let message = match scope {
        Some((_, generation)) => BackendMsg::ConnectionSnapshotUpdated(generation, state),
        None => BackendMsg::StateUpdated(state),
    };
    tx.send(message).await.ok().map(|()| captured_projects)
}

/// Maps a synchronous `RealtimeNotice` into its corresponding `BackendMsg` for live GPUI dispatch.
pub fn map_realtime_notice_to_backend_msg(
    notice: RealtimeNotice,
    connection: u64,
) -> Option<BackendMsg> {
    match notice {
        RealtimeNotice::SessionTranscriptChanged { session_id } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::SessionTranscriptChanged(session_id)),
        }),
        RealtimeNotice::SessionToolApprovalUpdated { session_id, .. } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::SessionToolApprovalChanged { session_id }),
        }),
        RealtimeNotice::SessionSecretRequestUpdated { session_id, .. } => {
            Some(BackendMsg::Scoped {
                connection,
                msg: Box::new(BackendMsg::SessionSecretRequestChanged { session_id }),
            })
        }
        RealtimeNotice::SessionQueueUpdated {
            session_id, reason, ..
        } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::SessionQueueChanged { session_id, reason }),
        }),
        RealtimeNotice::SessionTurnProgress {
            session_id,
            turn_id,
            label,
            phase,
            heartbeat,
        } => Some(BackendMsg::SessionTurnProgress {
            session_id,
            turn_id,
            label,
            phase,
            heartbeat,
        }),
        RealtimeNotice::SessionTurnFailed {
            session_id,
            error_code,
            ..
        } => Some(BackendMsg::SessionTurnFailed {
            connection,
            session_id,
            error_code,
        }),
        RealtimeNotice::BotGenUiBlock { bot_id, .. } => {
            Some(BackendMsg::BotGenUiBlockChanged(bot_id))
        }
        RealtimeNotice::BotPageUpdated {
            bot_id,
            page_id,
            revoked,
        } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::BotPageChanged {
                bot_id,
                page_id,
                revoked,
            }),
        }),
        RealtimeNotice::BotMemoryUpdated { bot_id, .. } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::BotMemoryChanged { bot_id }),
        }),
        RealtimeNotice::BotBrowserStep(ev) => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::BotBrowserStep(ev)),
        }),
        RealtimeNotice::BotBrowserWall(ev) => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::BotBrowserWall(ev)),
        }),
        RealtimeNotice::BotChatDelta {
            bot_id,
            conversation_id,
            message_id,
            seq,
            delta,
        } => Some(BackendMsg::BotChatDelta {
            bot_id,
            conversation_id,
            message_id,
            seq,
            delta,
        }),
        RealtimeNotice::BotChatDone {
            bot_id,
            conversation_id,
            message_id,
            content,
            ..
        } => Some(BackendMsg::BotChatDone {
            bot_id,
            conversation_id,
            message_id,
            content,
        }),
        RealtimeNotice::BotChatProgress {
            bot_id,
            conversation_id,
            message_id,
            phase,
            label,
            heartbeat,
        } => Some(BackendMsg::BotChatProgress {
            bot_id,
            conversation_id,
            progress: BotChatProgress {
                message_id,
                phase,
                is_final: None,
                label: (!label.trim().is_empty()).then_some(label),
                heartbeat,
            },
        }),
        RealtimeNotice::BotChatUpdated {
            bot_id,
            conversation_id,
            event_type,
            progress,
        } => {
            if event_type == "bot.chat.conversation_deleted" {
                Some(BackendMsg::BotsListChanged {
                    bot_id: Some(bot_id),
                })
            } else if event_type.starts_with("bot.chat.") {
                Some(BackendMsg::BotChatChanged {
                    bot_id,
                    conversation_id,
                    progress,
                })
            } else {
                Some(BackendMsg::BotScopeChanged(bot_id))
            }
        }
        RealtimeNotice::ConnectionBound => Some(BackendMsg::RealtimeConnectionBound),
        RealtimeNotice::Resynced { .. } => Some(BackendMsg::RealtimeGapResynced),
        RealtimeNotice::HeartbeatAck => Some(BackendMsg::HeartbeatAck),
        RealtimeNotice::HeartbeatMissed => Some(BackendMsg::HeartbeatMissed),
        RealtimeNotice::HostModeChanged { mode, .. } => Some(BackendMsg::HostModeChanged(mode)),
        RealtimeNotice::ProviderFailover(event) => {
            Some(BackendMsg::ProviderFailoverToast(connection, event))
        }
        RealtimeNotice::ProviderLimitReached(notice) => {
            Some(BackendMsg::ProviderLimitReached(connection, notice))
        }
        RealtimeNotice::PersonalStyleChanged => Some(BackendMsg::PersonalAssistChanged {
            connection,
            revoked: false,
        }),
        RealtimeNotice::PersonalAccessRevoked => Some(BackendMsg::PersonalAssistChanged {
            connection,
            revoked: true,
        }),
        RealtimeNotice::PersonalCapabilityChanged => {
            Some(BackendMsg::PersonalCapabilityChanged { connection })
        }
        RealtimeNotice::ProvidersUpdated { reason, .. } => {
            Some(BackendMsg::ProvidersUpdated { connection, reason })
        }
        RealtimeNotice::ScheduleUpdated { bot_id, .. } => {
            Some(BackendMsg::ScheduleUpdated { bot_id })
        }
        RealtimeNotice::AfCompositionsUpdated { project_id, .. } => {
            Some(BackendMsg::AfCompositionsUpdated {
                connection,
                project_id,
            })
        }
        RealtimeNotice::BotsEstopUpdated { active } => Some(BackendMsg::BotsEstopUpdated(active)),
        RealtimeNotice::BotsUpdated { bot_id, .. } => Some(BackendMsg::BotsListChanged { bot_id }),
        RealtimeNotice::BotApprovalsUpdated { bot_id, .. } => {
            Some(BackendMsg::BotApprovalsChanged { bot_id })
        }
        RealtimeNotice::AutomationsUpdated { .. } => Some(BackendMsg::AutomationsChanged),
        RealtimeNotice::FactoryChanged { project_id } => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::FactoryChanged(project_id)),
        }),
        RealtimeNotice::FactoryStopChanged => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::FactoryStopChanged),
        }),
        RealtimeNotice::SessionsAutoRetryChanged => Some(BackendMsg::Scoped {
            connection,
            msg: Box::new(BackendMsg::SessionsAutoRetryChanged),
        }),
        RealtimeNotice::ConnectorsUpdated { .. } => Some(BackendMsg::ConnectorsChanged),
        RealtimeNotice::WorkflowUpdated { bot_id, run_id, .. } => {
            Some(BackendMsg::WorkflowChanged { bot_id, run_id })
        }
        RealtimeNotice::RoomMessage {
            room_id,
            chain_id,
            state,
            turn_seq,
            message,
        } => Some(BackendMsg::RoomMessageEvent {
            room_id,
            chain_id,
            state,
            turn_seq,
            message: message.map(|m| *m),
        }),
        RealtimeNotice::RoomUpdated {
            room_id,
            event_type,
            name,
            mode,
            state,
            turn_owner,
            turn_seq,
            hop_count,
            max_hops,
            active_chain_id,
            halt_reason,
            members,
        } => Some(BackendMsg::RoomUpdatedEvent {
            room_id,
            event_type,
            name,
            mode,
            state,
            turn_owner,
            turn_seq,
            hop_count,
            max_hops,
            active_chain_id,
            halt_reason,
            members,
        }),
        RealtimeNotice::RoomProgress(ev) => Some(BackendMsg::RoomProgressEvent(ev)),
        RealtimeNotice::QaResult {
            project_id, af_run, ..
        } => Some(BackendMsg::QaResultUpdated { project_id, af_run }),
        RealtimeNotice::QaMobileActivity {
            platform,
            device_id,
            ..
        } => Some(BackendMsg::OpenQaMobileDevice {
            platform,
            device_id,
        }),
        RealtimeNotice::SwarmBatchUpdated(ev) => Some(BackendMsg::SwarmBatchRealtime(ev)),
        RealtimeNotice::ConnectionChanged(conn_state) => {
            Some(BackendMsg::RealtimeConnectionChanged(conn_state))
        }
        RealtimeNotice::SnapshotLoaded { .. }
        | RealtimeNotice::EventsApplied { .. }
        | RealtimeNotice::InboxUpdated { .. }
        | RealtimeNotice::RunnerUpdated
        | RealtimeNotice::BotBrowserScreenshot(_)
        | RealtimeNotice::SessionArchived { .. }
        | RealtimeNotice::ProjectRemoved { .. }
        | RealtimeNotice::ServerError { .. } => None,
    }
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
                let stale_handle = {
                    let mut slot = rt_slot.lock().expect("realtime slot");
                    if rt_gen.load(Ordering::Acquire) == expected_gen {
                        *slot = Some(handle);
                        None
                    } else {
                        Some(handle)
                    }
                };
                if let Some(stale) = stale_handle {
                    stale.shutdown().await;
                    return;
                }
                let initial = state_rx.borrow().clone();
                let _ = tx
                    .send(BackendMsg::ConnectionSnapshotUpdated(
                        expected_gen,
                        Box::new(initial),
                    ))
                    .await;
                let tx_notices = tx.clone();
                let client_notices = client.clone();
                let rt_slot_notices = rt_slot.clone();
                let notice_connection = rt_gen.clone();
                tokio::spawn(async move {
                    loop {
                        let notice = notice_rx.recv().await;
                        if notice_connection.load(Ordering::Acquire) != expected_gen {
                            break;
                        }
                        match notice {
                            Ok(RealtimeNotice::BotBrowserScreenshot(ev)) => {
                                let tx_shot = tx_notices.clone();
                                let client_shot = client_notices.clone();
                                let active = notice_connection.clone();
                                tokio::spawn(async move {
                                    if active.load(Ordering::Acquire) != expected_gen {
                                        return;
                                    }
                                    let png_bytes = client_shot
                                        .get_bot_browser_screenshot(&ev.bot_id, &ev.artifact_id)
                                        .await
                                        .ok()
                                        .and_then(cap_screenshot_bytes);
                                    if active.load(Ordering::Acquire) != expected_gen {
                                        return;
                                    }
                                    let _ = tx_shot
                                        .send(BackendMsg::Scoped {
                                            connection: expected_gen,
                                            msg: Box::new(BackendMsg::BotBrowserScreenshot {
                                                event: ev,
                                                png_bytes,
                                            }),
                                        })
                                        .await;
                                });
                            }
                            Ok(RealtimeNotice::ProvidersUpdated { reason, .. }) => {
                                let client_snap = client_notices.clone();
                                let rt_snap = rt_slot_notices.clone();
                                let tx_snap = tx_notices.clone();
                                let active = notice_connection.clone();
                                tokio::spawn(async move {
                                    refresh_connection_snapshot(
                                        &client_snap,
                                        &rt_snap,
                                        &tx_snap,
                                        Some((&active, expected_gen)),
                                    )
                                    .await;
                                });
                                let _ = tx_notices
                                    .send(BackendMsg::ProvidersUpdated {
                                        connection: expected_gen,
                                        reason,
                                    })
                                    .await;
                            }
                            Ok(notice) => {
                                if let Some(msg) =
                                    map_realtime_notice_to_backend_msg(notice, expected_gen)
                                {
                                    let _ = tx_notices.send(msg).await;
                                }
                            }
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
                        .send(BackendMsg::ConnectionSnapshotUpdated(
                            expected_gen,
                            Box::new(next),
                        ))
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
                    let delay = jittered_snapshot_backoff(attempt, policy, snapshot_jitter_seed());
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

const SYSTEM_PROMPT_TAGS: [&str; 5] = [
    "codeden_status",
    "codeden_updates",
    "agentflow_status",
    "agentflow_updates",
    "system-reminder",
];

const MAX_INLINE_SUMMARY_CHARS: usize = 160;
const MAX_DIFF_FILES_IN_MEMORY: usize = 250;
const MAX_DIFF_PATCH_BYTES_PER_FILE: usize = 256 * 1024;
const MAX_SESSION_FILE_PREVIEW_BYTES: usize = 512 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 4 * 1024 * 1024;

pub fn cap_diff_result(mut diff: DiffResult) -> DiffResult {
    diff.files.truncate(MAX_DIFF_FILES_IN_MEMORY);
    for file in &mut diff.files {
        if file.patch.len() > MAX_DIFF_PATCH_BYTES_PER_FILE {
            let mut end = MAX_DIFF_PATCH_BYTES_PER_FILE;
            while end > 0 && !file.patch.is_char_boundary(end) {
                end -= 1;
            }
            if let Some(nl) = file.patch[..end].rfind('\n') {
                end = nl + 1;
            }
            file.patch.truncate(end);
        }
    }
    diff
}

pub fn cap_session_file_content(
    mut content: SessionFileContentResponse,
) -> SessionFileContentResponse {
    if content.content.len() > MAX_SESSION_FILE_PREVIEW_BYTES {
        let mut end = MAX_SESSION_FILE_PREVIEW_BYTES;
        while end > 0 && !content.content.is_char_boundary(end) {
            end -= 1;
        }
        content.content.truncate(end);
        content.truncated = true;
    }
    content
}

pub fn cap_screenshot_bytes(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > MAX_SCREENSHOT_BYTES {
        None
    } else {
        Some(bytes)
    }
}

pub fn map_diff_response(
    response: std::result::Result<DiffResult, DeskError>,
    scope: DiffScope,
) -> std::result::Result<DiffResult, String> {
    match response {
        Ok(diff) => Ok(cap_diff_result(diff)),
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
        DeskError::HttpStatus { status, message } => {
            let lower = message.to_ascii_lowercase();
            lower.contains("session_file_evidence_unavailable")
                || lower.contains("turn_file_evidence_unavailable")
                || (*status == 409
                    && (lower.contains("no_checkpoints") || lower.contains("no checkpoints yet")))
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

fn parse_utc_offset_minutes(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let (sign, rest) = match trimmed.as_bytes().first().copied()? {
        b'+' => (1, &trimmed[1..]),
        b'-' => (-1, &trimmed[1..]),
        _ => return None,
    };
    if !rest.is_ascii() {
        return None;
    }
    let (hh_str, mm_str) = match rest.len() {
        2 if rest.bytes().all(|b| b.is_ascii_digit()) => (rest, "00"),
        4 if rest.bytes().all(|b| b.is_ascii_digit()) => (&rest[0..2], &rest[2..4]),
        5 if rest.as_bytes()[2] == b':'
            && rest[0..2].bytes().all(|b| b.is_ascii_digit())
            && rest[3..5].bytes().all(|b| b.is_ascii_digit()) =>
        {
            (&rest[0..2], &rest[3..5])
        }
        _ => return None,
    };
    let hh: i32 = hh_str.parse().ok()?;
    let mm: i32 = mm_str.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some(sign * (hh * 60 + mm))
}

fn local_utc_offset_minutes() -> i32 {
    static LOCAL_UTC_OFFSET_MINUTES: OnceLock<i32> = OnceLock::new();
    *LOCAL_UTC_OFFSET_MINUTES.get_or_init(|| {
        #[cfg(unix)]
        {
            if let Ok(output) = std::process::Command::new("date").arg("+%z").output()
                && output.status.success()
                && let Ok(text) = std::str::from_utf8(&output.stdout)
                && let Some(minutes) = parse_utc_offset_minutes(text)
            {
                return minutes;
            }
        }
        0
    })
}

pub(crate) fn format_iso_hhmm_with_offset(raw: &str, target_offset_minutes: i32) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let time_part = trimmed
        .split_once(['T', 't', ' '])
        .map(|(_, t)| t.trim())
        .unwrap_or(trimmed);
    let hm = time_part.get(..5)?;
    let bytes = hm.as_bytes();
    if bytes[2] != b':'
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return None;
    }
    let hour: i32 = hm[0..2].parse().ok()?;
    let min: i32 = hm[3..5].parse().ok()?;
    if hour > 23 || min > 59 {
        return None;
    }

    let mut rest = &time_part[5..];
    if let Some(after_colon) = rest.strip_prefix(':') {
        let sec_str = after_colon.get(..2)?;
        if !sec_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let sec: u8 = sec_str.parse().ok()?;
        if sec > 60 {
            return None;
        }
        rest = &after_colon[2..];
    }
    if let Some(after_dot) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(',')) {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 {
            return None;
        }
        rest = &after_dot[frac_len..];
    }

    let tz = rest.trim_start();
    if tz.is_empty() {
        return Some(hm.to_string());
    }
    let source_offset = parse_utc_offset_minutes(tz)?;
    let shifted_minutes =
        (hour * 60 + min - source_offset + target_offset_minutes).rem_euclid(24 * 60);
    Some(format!(
        "{:02}:{:02}",
        shifted_minutes / 60,
        shifted_minutes % 60
    ))
}

pub(crate) fn format_iso_hhmm(raw: &str) -> Option<String> {
    format_iso_hhmm_with_offset(raw, local_utc_offset_minutes())
}

pub(crate) fn format_epoch_ms_hhmm(ms: i64) -> String {
    let total_minutes =
        (ms.div_euclid(60_000) + i64::from(local_utc_offset_minutes())).rem_euclid(24 * 60);
    format!("{:02}:{:02}", total_minutes / 60, total_minutes % 60)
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
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        });
        *self = Self::default();
    }
}

pub fn build_subagent_projection(
    snap: &SessionSnapshot,
) -> desk_protocol::SubagentParentProjection {
    let parent_autonomy = desk_protocol::SubagentAutonomyLevel::from_raw(
        snap.session.autonomy.as_deref().unwrap_or_default(),
    );
    desk_protocol::SubagentParentProjection::from_snapshot(
        snap,
        desk_protocol::LiveStreamSupport::Unknown,
        parent_autonomy,
    )
}

pub fn extract_error_resets_at(
    snap: &SessionSnapshot,
) -> (HashMap<String, String>, Option<String>, Option<String>) {
    let valid_rfc3339 = |raw: Option<&str>| -> Option<String> {
        let trimmed = raw?.trim();
        if trimmed.is_empty() || chrono::DateTime::parse_from_rfc3339(trimmed).is_err() {
            return None;
        }
        Some(trimmed.to_string())
    };

    let mut turn_by_key: HashMap<(&str, &str), &desk_protocol::Turn> = HashMap::new();
    for turn in &snap.turns {
        if turn.session_id == snap.session.id {
            turn_by_key.insert((turn.thread_id.as_str(), turn.id.as_str()), turn);
        }
    }

    let mut item_resets_at = HashMap::new();
    let mut item_reset_by_turn: HashMap<(&str, &str), String> = HashMap::new();
    for rec in &snap.items {
        if rec.session_id != snap.session.id {
            continue;
        }
        let Item::Error(err_item) = &rec.item else {
            continue;
        };
        let same_turn = turn_by_key
            .get(&(rec.thread_id.as_str(), rec.turn_id.as_str()))
            .copied();
        let item_code = err_item.error.code.as_deref().map(str::trim);
        let turn_reset = same_turn.and_then(|turn| {
            let err = turn.error.as_ref()?;
            let turn_code = err.code.as_deref().map(str::trim);
            if item_code.is_some() && turn_code.is_some() && item_code != turn_code {
                return None;
            }
            valid_rfc3339(err.resets_at.as_deref())
        });
        let resolved = valid_rfc3339(err_item.error.resets_at.as_deref()).or(turn_reset);
        if let Some(reset) = resolved {
            item_resets_at.insert(err_item.id.clone(), reset.clone());
            if item_code == Some("usage_limit_reached") {
                item_reset_by_turn
                    .entry((rec.thread_id.as_str(), rec.turn_id.as_str()))
                    .or_insert(reset);
            }
        }
    }

    let root = snap
        .session
        .root_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .or_else(|| {
            let mut roots = snap.threads.iter().filter(|t| {
                t.session_id == snap.session.id
                    && t.parent_thread_id
                        .as_deref()
                        .is_none_or(|p| p.trim().is_empty())
            });
            let first = roots.next()?;
            if roots.next().is_some() {
                return None;
            }
            let id = first.id.trim();
            (!id.is_empty()).then_some(id)
        });
    let latest_turn = root.and_then(|root_id| {
        snap.turns
            .iter()
            .filter(|turn| turn.session_id == snap.session.id && turn.thread_id == root_id)
            .max_by_key(|turn| {
                (
                    turn.row_id,
                    chrono::DateTime::parse_from_rfc3339(&turn.started_at).ok(),
                )
            })
    });
    let latest_turn_id = latest_turn.map(|t| t.id.clone());
    let latest_limit_resets_at = latest_turn.and_then(|turn| {
        if turn.status != TurnStatus::Failed {
            return None;
        }
        let err = turn.error.as_ref()?;
        if err.code.as_deref().map(str::trim) != Some("usage_limit_reached") {
            return None;
        }
        valid_rfc3339(err.resets_at.as_deref()).or_else(|| {
            item_reset_by_turn
                .get(&(turn.thread_id.as_str(), turn.id.as_str()))
                .cloned()
        })
    });

    (item_resets_at, latest_turn_id, latest_limit_resets_at)
}

pub fn build_thread_items(snap: &SessionSnapshot) -> Vec<ThreadItemView> {
    let mut out = Vec::new();
    let mut dated_user_days = HashSet::new();
    let mut items_by_turn: HashMap<&str, Vec<&desk_protocol::ItemRecord>> = HashMap::new();
    for rec in &snap.items {
        if rec.session_id != snap.session.id {
            continue;
        }
        items_by_turn
            .entry(rec.turn_id.as_str())
            .or_default()
            .push(rec);
    }
    for group in items_by_turn.values_mut() {
        group.sort_by_key(|r| r.position);
    }

    let mut queued_turn_ids: HashSet<&str> = HashSet::new();
    for turn in &snap.turns {
        if turn.session_id == snap.session.id && turn.status == TurnStatus::Queued {
            queued_turn_ids.insert(turn.id.as_str());
        }
    }

    for turn in &snap.turns {
        if turn.session_id != snap.session.id || turn.status == TurnStatus::Queued {
            continue;
        }
        if let Some(mut records) = items_by_turn.remove(turn.id.as_str()) {
            records.retain(|rec| {
                rec.thread_id == turn.thread_id
                    && !is_hidden_queued_owner_message(rec, &queued_turn_ids)
            });
            collect_item_views(&records, Some(turn), &mut dated_user_days, &mut out);
        }
    }

    let mut remaining: Vec<&desk_protocol::ItemRecord> = items_by_turn
        .into_values()
        .flatten()
        .filter(|rec| !is_hidden_queued_owner_message(rec, &queued_turn_ids))
        .collect();
    remaining.sort_by_key(|r| r.position);
    collect_item_views(&remaining, None, &mut dated_user_days, &mut out);
    let mut deduped: Vec<ThreadItemView> = Vec::with_capacity(out.len());
    let mut check_row_by_chain: HashMap<String, usize> = HashMap::new();
    for item in out {
        if let ThreadRoleKind::CompletionCheck(ref check) = item.role_kind {
            if let Some(&idx) = check_row_by_chain.get(&check.chain_id) {
                deduped[idx] = item;
                continue;
            }
            check_row_by_chain.insert(check.chain_id.clone(), deduped.len());
        }
        deduped.push(item);
    }
    deduped
}

fn is_hidden_queued_owner_message(
    rec: &desk_protocol::ItemRecord,
    queued_turn_ids: &HashSet<&str>,
) -> bool {
    let Item::UserMessage(u) = &rec.item else {
        return false;
    };
    if u.input.origin.as_deref() != Some("owner") {
        return false;
    }
    queued_turn_ids.contains(rec.turn_id.as_str()) || u.status == ItemStatus::Cancelled
}

fn sanitize_queue_error_ko(err: &DeskError, fallback: &str) -> String {
    if err.is_read_only_device() {
        return "보기 전용이라 대기 메시지를 바꿀 수 없어요.".to_string();
    }
    if matches!(err, DeskError::SessionRevoked)
        || matches!(err, DeskError::HttpStatus { status: 401, .. })
    {
        return "로그인이 풀렸어요. 다시 로그인한 뒤 시도해 주세요.".to_string();
    }
    if err.is_host_boot_hold() {
        return "서버가 새 작업을 받지 않는 상태예요. 잠시 뒤 다시 시도해 주세요.".to_string();
    }
    if let Some(msg) = err.refusal_message() {
        return msg;
    }
    fallback.to_string()
}

fn collect_item_views(
    records: &[&desk_protocol::ItemRecord],
    turn: Option<&desk_protocol::Turn>,
    dated_user_days: &mut HashSet<NaiveDate>,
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

        if let Some(view) = item_to_view(rec, turn, dated_user_days) {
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
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    }
}

fn core_inline_blocks(
    item_id: &str,
    blocks: &[desk_protocol::InlineGenUiBlock],
) -> Option<Arc<Vec<crate::genui_view::CoreInlineBlock>>> {
    let resolved: Vec<_> = blocks
        .iter()
        .map(|entry| crate::genui_view::CoreInlineBlock::resolve(item_id, entry))
        .collect();
    (!resolved.is_empty()).then(|| Arc::new(resolved))
}

pub fn last_completed_side_chat_answer(snap: &desk_protocol::SessionSnapshot) -> Option<String> {
    let turn_status: HashMap<&str, TurnStatus> = snap
        .turns
        .iter()
        .map(|t| (t.id.as_str(), t.status))
        .collect();
    let root_thread = snap
        .threads
        .iter()
        .find(|t| t.parent_thread_id.is_none())
        .map(|t| t.id.as_str());
    snap.items.iter().rev().find_map(|rec| {
        if let Some(root) = root_thread
            && rec.thread_id != root
        {
            return None;
        }
        if turn_status.get(rec.turn_id.as_str()).copied() != Some(TurnStatus::Completed) {
            return None;
        }
        let Item::AssistantMessage(a) = &rec.item else {
            return None;
        };
        let text = a.text.trim();
        (!text.is_empty()).then(|| text.to_string())
    })
}

fn item_to_view(
    rec: &desk_protocol::ItemRecord,
    turn: Option<&desk_protocol::Turn>,
    dated_user_days: &mut HashSet<NaiveDate>,
) -> Option<ThreadItemView> {
    let id = rec.item.id().unwrap_or("item").to_string();

    match &rec.item {
        Item::UserMessage(u) => {
            let raw_text = if u.side_chat_delivery.is_some() {
                desk_protocol::strip_side_chat_header(&u.input.text)
            } else {
                u.input.text.as_str()
            };
            let text_body = sanitize_user_prompt(raw_text);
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
                meta: thread_timestamp(&rec.created_at, Some(dated_user_days)),
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            })
        }
        Item::AssistantMessage(a) => {
            let cleaned = desk_protocol::bot_guard::scrub_legacy_brand(a.text.trim());
            let trimmed = cleaned.trim();
            let file_evidence = turn
                .filter(|t| !t.id.is_empty() && !t.thread_id.is_empty() && !t.session_id.is_empty())
                .and(a.file_evidence.as_ref())
                .cloned();
            if a.status != ItemStatus::InProgress && trimmed.is_empty() && file_evidence.is_none() {
                return None;
            }
            let meta = if a.status == ItemStatus::InProgress {
                Some("작성 중…".to_string())
            } else {
                thread_timestamp(&rec.created_at, None)
            };
            let genui_blocks = core_inline_blocks(&id, &a.genui_blocks);
            Some(ThreadItemView {
                id,
                badge: "에이전트".to_string(),
                role_kind: ThreadRoleKind::Assistant,
                body: trimmed.to_string(),
                meta,
                error_summary: None,
                file_evidence,
                genui_blocks,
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
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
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
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            })
        }
        Item::Error(e) => Some(ThreadItemView {
            id,
            badge: "오류".to_string(),
            role_kind: ThreadRoleKind::Error,
            body: e.error.message.trim().to_string(),
            meta: e.error.code.clone(),
            error_summary: None,
            file_evidence: turn
                .filter(|t| !t.id.is_empty() && !t.thread_id.is_empty() && !t.session_id.is_empty())
                .and(e.file_evidence.as_ref())
                .cloned(),
            genui_blocks: None,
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
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            })
        }
        Item::Other(v) => {
            let kind = match rec.item.kind_name() {
                "unknown" => v
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown"),
                other => other,
            };
            format_other_item(
                id,
                kind,
                v,
                turn.is_some_and(|t| t.status != TurnStatus::Running),
            )
        }
    }
}

fn thread_timestamp(raw: &str, dated_user_days: Option<&mut HashSet<NaiveDate>>) -> Option<String> {
    let raw = raw.trim();
    let local = DateTime::parse_from_rfc3339(raw)
        .ok()
        .or_else(|| parse_thread_minute_timestamp(raw))?
        .with_timezone(&Local);
    let first_on_day = dated_user_days.is_some_and(|days| days.insert(local.date_naive()));
    Some(if first_on_day {
        format!(
            "{}/{} {:02}:{:02}",
            local.month(),
            local.day(),
            local.hour(),
            local.minute()
        )
    } else {
        format!("{:02}:{:02}", local.hour(), local.minute())
    })
}

fn parse_thread_minute_timestamp(raw: &str) -> Option<DateTime<chrono::FixedOffset>> {
    use chrono::{FixedOffset, NaiveTime, TimeZone};

    let (minute, zone) = raw.split_at_checked(16)?;
    if !minute.is_ascii() || !matches!(minute.as_bytes()[10], b'T' | b't' | b' ') {
        return None;
    }
    let date = NaiveDate::parse_from_str(&minute[..10], "%Y-%m-%d").ok()?;
    let time = NaiveTime::parse_from_str(&minute[11..], "%H:%M").ok()?;
    let offset = FixedOffset::east_opt(parse_utc_offset_minutes(zone)? * 60)?;
    offset.from_local_datetime(&date.and_time(time)).single()
}

fn format_tool_call_item(id: String, t: &ToolCallItemFields) -> ThreadItemView {
    let tool_name = t.tool_name.trim();
    let badge = match tool_name.to_ascii_lowercase().as_str() {
        "" | "mcp_tool_call" => t
            .tool
            .as_deref()
            .and_then(clean_non_json_inline)
            .unwrap_or_else(|| {
                if tool_name.is_empty() {
                    "도구".to_string()
                } else {
                    "MCP 도구".to_string()
                }
            }),
        "command_execution" => "명령 실행".to_string(),
        "file_change" => "파일 변경".to_string(),
        "web_search" => "웹 검색".to_string(),
        _ => tool_name.to_string(),
    };

    let summary = t
        .title
        .as_deref()
        .and_then(clean_non_json_inline)
        .or_else(|| t.command.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.path.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.changes.as_deref().and_then(summarize_file_changes_slice))
        .or_else(|| t.query.as_deref().and_then(clean_non_json_inline))
        .or_else(|| t.url.as_deref().and_then(clean_non_json_inline))
        .or_else(|| format_mcp_target(t.server.as_deref(), t.tool.as_deref()))
        .or_else(|| t.action.as_deref().and_then(clean_non_json_inline))
        .or_else(|| {
            t.input
                .as_ref()
                .and_then(|v| summarize_json_value(v, false))
        })
        .or_else(|| {
            t.output
                .as_ref()
                .and_then(|o| summarize_output_text(&o.text))
        })
        .unwrap_or_else(|| badge.clone());

    let output_redacted = t
        .output
        .as_ref()
        .is_some_and(|o| is_exact_redacted_output_marker(o.text.trim()));
    let body = if output_redacted {
        with_redacted_output_notice(&summary)
    } else {
        truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS)
    };
    let error_summary = dedupe_redacted_error_summary(&body, extract_tool_call_error_summary(t));
    let meta = match t.status {
        ItemStatus::InProgress => Some("실행 중".to_string()),
        ItemStatus::Failed => match t.exit_code {
            Some(code) if code != 0 => Some(format!("실패 (exit {code})")),
            _ => Some("실패".to_string()),
        },
        ItemStatus::Declined | ItemStatus::Cancelled => Some("취소됨".to_string()),
        _ if t.error.is_some() => Some("실패".to_string()),
        _ => match t.exit_code {
            Some(code) if code != 0 => Some(format!("실패 (exit {code})")),
            _ => t.duration_ms.map(|ms| format!("{ms}ms")),
        },
    };

    ThreadItemView {
        id,
        badge,
        role_kind: ThreadRoleKind::Tool,
        body,
        meta,
        error_summary,
        file_evidence: None,
        genui_blocks: None,
    }
}

fn with_redacted_output_notice(summary: &str) -> String {
    if summary == REDACTED_OUTPUT_NOTICE {
        return summary.to_string();
    }
    let suffix = format!(" · {REDACTED_OUTPUT_NOTICE}");
    let suffix_len = suffix.chars().count();
    if summary.chars().count() + suffix_len <= MAX_INLINE_SUMMARY_CHARS {
        return format!("{summary}{suffix}");
    }
    let head_max = MAX_INLINE_SUMMARY_CHARS.saturating_sub(suffix_len + 1);
    format!("{}{suffix}", truncate_inline(summary, head_max))
}

fn dedupe_redacted_error_summary(body: &str, error_summary: Option<String>) -> Option<String> {
    if !body.contains(REDACTED_OUTPUT_NOTICE) {
        return error_summary;
    }
    let err = error_summary?;
    if err == REDACTED_OUTPUT_NOTICE {
        return None;
    }
    if let Some(code) = err.strip_suffix(&format!(": {REDACTED_OUTPUT_NOTICE}")) {
        let code = code.trim();
        return if code.is_empty() {
            None
        } else {
            Some(code.to_string())
        };
    }
    Some(err)
}

fn clean_error_message_inline(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_exact_redacted_output_marker(trimmed) {
        return Some(REDACTED_OUTPUT_NOTICE.to_string());
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|val| summarize_error_json_value(&val, 0));
    }
    first_meaningful_line(trimmed)
}

fn extract_tool_call_error_summary(t: &ToolCallItemFields) -> Option<String> {
    let non_zero_exit = t.exit_code.is_some_and(|code| code != 0);
    let is_failed = matches!(t.status, ItemStatus::Failed | ItemStatus::Declined)
        || t.error.is_some()
        || non_zero_exit;
    if !is_failed {
        return None;
    }
    if let Some(err) = t.error.as_ref()
        && let Some(msg) = clean_error_message_inline(&err.message)
    {
        let combined = match err.code.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(code)
                if !msg
                    .to_ascii_lowercase()
                    .contains(&code.to_ascii_lowercase()) =>
            {
                format!("{code}: {msg}")
            }
            _ => msg,
        };
        return Some(truncate_inline(&combined, MAX_INLINE_SUMMARY_CHARS));
    }
    if let Some(output) = t.output.as_ref()
        && let Some(summary) = summarize_error_output_text(&output.text)
    {
        return Some(truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS));
    }
    None
}

fn summarize_error_json_value(val: &serde_json::Value, depth: usize) -> Option<String> {
    if depth >= 5 {
        return None;
    }
    match val {
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if is_exact_redacted_output_marker(trimmed) {
                Some(REDACTED_OUTPUT_NOTICE.to_string())
            } else if looks_like_json_blob(trimmed) {
                serde_json::from_str::<serde_json::Value>(trimmed)
                    .ok()
                    .and_then(|inner| summarize_error_json_value(&inner, depth + 1))
            } else {
                first_error_line(trimmed)
            }
        }
        serde_json::Value::Array(items) => items
            .iter()
            .find_map(|item| summarize_error_json_value(item, depth + 1)),
        serde_json::Value::Object(map) => {
            for key in [
                "error",
                "message",
                "detail",
                "reason",
                "stderr",
                "summary",
                "text",
                "description",
                "content",
            ] {
                if let Some(field) = map.get(key)
                    && let Some(found) = summarize_error_json_value(field, depth + 1)
                {
                    return Some(found);
                }
            }
            if map.len() == 1
                && let Some((_, inner)) = map.iter().next()
            {
                return summarize_error_json_value(inner, depth + 1);
            }
            None
        }
        _ => None,
    }
}

fn first_error_line(raw: &str) -> Option<String> {
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let preferred = lines
        .iter()
        .copied()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.starts_with("error")
                || lower.starts_with("fatal")
                || lower.starts_with("panic")
                || lower.starts_with("exception")
                || lower.starts_with("failed")
                || lower.starts_with("fail:")
                || lower.contains("error:")
                || lower.contains("error[")
                || lower.contains("command not found")
                || lower.contains("permission denied")
                || lower.contains("no such file")
                || lower.contains("timed out")
                || lower.contains("enoent")
                || lower.contains("eacces")
                || lower.contains("unauthorized")
                || lower.contains("forbidden")
        })
        .unwrap_or(lines[0]);
    let collapsed: String = preferred.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

fn summarize_error_output_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_exact_redacted_output_marker(trimmed) {
        return Some(REDACTED_OUTPUT_NOTICE.to_string());
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|val| summarize_error_json_value(&val, 0));
    }
    first_error_line(trimmed)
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
        let is_error = v
            .get("isError")
            .or_else(|| v.get("is_error"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
            || v.get("status")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| {
                    matches!(
                        s.trim().to_ascii_lowercase().as_str(),
                        "failed" | "error" | "declined"
                    )
                })
            || v.get("error").is_some_and(|e| !e.is_null());
        let error_summary = if is_error {
            v.get("error")
                .and_then(|e| summarize_error_json_value(e, 0))
                .or_else(|| {
                    v.get("message")
                        .or_else(|| v.get("summary"))
                        .and_then(serde_json::Value::as_str)
                        .and_then(summarize_error_output_text)
                })
                .or_else(|| {
                    v.get("output")
                        .and_then(|o| {
                            o.as_str()
                                .or_else(|| o.get("text").and_then(serde_json::Value::as_str))
                        })
                        .and_then(summarize_error_output_text)
                })
                .or_else(|| {
                    v.get("content")
                        .and_then(|c| summarize_error_json_value(c, 0))
                        .or_else(|| {
                            v.get("text")
                                .and_then(serde_json::Value::as_str)
                                .and_then(summarize_error_output_text)
                        })
                })
                .map(|s| truncate_inline(&s, MAX_INLINE_SUMMARY_CHARS))
        } else {
            None
        };
        let meta = if is_error {
            Some("실패".to_string())
        } else {
            v.get("durationMs")
                .or_else(|| v.get("duration_ms"))
                .and_then(serde_json::Value::as_u64)
                .map(|ms| format!("{ms}ms"))
        };
        let output_redacted = v
            .get("output")
            .and_then(|o| {
                o.as_str()
                    .or_else(|| o.get("text").and_then(serde_json::Value::as_str))
            })
            .is_some_and(|s| is_exact_redacted_output_marker(s.trim()))
            || v.get("content")
                .or_else(|| v.get("text"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| is_exact_redacted_output_marker(s.trim()));
        let body = if output_redacted {
            with_redacted_output_notice(&summary)
        } else {
            truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS)
        };
        let error_summary = dedupe_redacted_error_summary(&body, error_summary);
        return Some(ThreadItemView {
            id,
            badge: name.to_string(),
            role_kind: ThreadRoleKind::Tool,
            body,
            meta,
            error_summary,
            file_evidence: None,
            genui_blocks: None,
        });
    }

    let lower_kind = kind.trim().to_ascii_lowercase();
    if lower_kind == "todo_list"
        && let Some(list) = TodoList::from_item(v, turn_ended)
    {
        return Some(ThreadItemView {
            id,
            badge: list.title(),
            body: list.plain_text(),
            role_kind: ThreadRoleKind::TodoList(Arc::new(list)),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        });
    }
    if lower_kind == "completion_check" {
        let check = completion_check::from_item(v)?;
        let lang = crate::ui_components::nara::NaraDisplayLang::Ko;
        return Some(ThreadItemView {
            id,
            badge: completion_check::title(&check, lang).to_string(),
            body: completion_check::plain_text(&check, lang),
            role_kind: ThreadRoleKind::CompletionCheck(Arc::new(check)),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        });
    }
    if lower_kind == "plan"
        && let Some(plan_summary) = format_codex_plan_summary(v)
    {
        return Some(ThreadItemView {
            id,
            badge: "계획".to_string(),
            role_kind: ThreadRoleKind::Other,
            body: truncate_inline(&plan_summary, MAX_INLINE_SUMMARY_CHARS),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        });
    }
    if lower_kind == "user_question"
        && let Some(summary) = format_user_question_summary(v)
    {
        let status = v
            .get("status")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let badge = match status.as_deref() {
            Some("completed") => "응답 저장됨",
            Some("cancelled" | "declined") => "질문 취소됨",
            _ => "질문 대기",
        };
        return Some(ThreadItemView {
            id,
            badge: badge.to_string(),
            role_kind: ThreadRoleKind::Other,
            body: truncate_inline(&summary, MAX_INLINE_SUMMARY_CHARS),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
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

    let badge = match lower_kind.as_str() {
        "approval_request" => classify_approval_request_badge(v, turn_ended),
        "user_question" => "질문",
        "todo_list" => "할 일",
        "plan" => "계획",
        "reasoning" => "생각",
        "subagent" => "하위 에이전트",
        _ => "기록",
    };

    Some(ThreadItemView {
        id,
        badge: badge.to_string(),
        role_kind: ThreadRoleKind::Other,
        body: truncate_inline(&readable, MAX_INLINE_SUMMARY_CHARS),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    })
}

fn format_user_question_summary(v: &serde_json::Value) -> Option<String> {
    let questions = v.get("questions").and_then(serde_json::Value::as_array)?;
    let mut parts = Vec::new();
    for q in questions {
        if let Some(prompt) = q
            .get("question")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(prompt.to_string());
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join(" · "))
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
            .and_then(|val| summarize_json_value(&val, false));
    }
    first_meaningful_line(trimmed)
}

pub(crate) const REDACTED_OUTPUT_NOTICE: &str = "비밀 값이 있을 수 있어 출력을 가렸어요.";

fn is_exact_redacted_output_marker(trimmed: &str) -> bool {
    trimmed
        .strip_prefix("[REDACTED sha256:")
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|hex| hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn summarize_output_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_exact_redacted_output_marker(trimmed) {
        return Some(REDACTED_OUTPUT_NOTICE.to_string());
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|val| summarize_json_value(&val, true))
            .or_else(|| Some("결과 수신 완료".to_string()));
    }
    first_meaningful_line(trimmed)
}

fn format_codex_plan_summary(v: &serde_json::Value) -> Option<String> {
    if let Some(text) = v
        .get("text")
        .or_else(|| v.get("summary"))
        .and_then(serde_json::Value::as_str)
        .and_then(clean_non_json_inline)
    {
        return Some(text);
    }
    let steps = v
        .get("steps")
        .or_else(|| v.get("items"))
        .and_then(serde_json::Value::as_array)?;
    let lines: Vec<String> = steps
        .iter()
        .filter_map(|s| {
            s.as_str().and_then(clean_non_json_inline).or_else(|| {
                s.get("text")
                    .or_else(|| s.get("step"))
                    .or_else(|| s.get("title"))
                    .and_then(serde_json::Value::as_str)
                    .and_then(clean_non_json_inline)
            })
        })
        .take(3)
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join(" · "))
    }
}

fn summarize_file_changes_slice(changes: &[serde_json::Value]) -> Option<String> {
    summarize_file_changes_slice_mode(changes, 0, false)
}

fn summarize_file_changes_slice_mode(
    changes: &[serde_json::Value],
    depth: usize,
    for_output: bool,
) -> Option<String> {
    let mut saw_exact_marker = false;
    let paths: Vec<String> = changes
        .iter()
        .filter_map(|c| {
            let raw = c.get("path").and_then(serde_json::Value::as_str)?;
            if is_exact_redacted_output_marker(raw.trim()) {
                saw_exact_marker = true;
                return None;
            }
            summarize_json_string_field(raw, depth + 1, false)
        })
        .collect();
    if paths.is_empty() {
        (for_output && saw_exact_marker).then(|| REDACTED_OUTPUT_NOTICE.to_string())
    } else if paths.len() == 1 {
        Some(paths[0].clone())
    } else {
        Some(format!("{} 외 {}개 파일", paths[0], paths.len() - 1))
    }
}

fn format_mcp_target(server: Option<&str>, tool: Option<&str>) -> Option<String> {
    format_mcp_target_mode(server, tool, 0, false)
}

fn format_mcp_target_mode(
    server: Option<&str>,
    tool: Option<&str>,
    depth: usize,
    for_output: bool,
) -> Option<String> {
    let mut saw_exact_marker = false;
    let mut clean_part = |raw: Option<&str>| -> Option<String> {
        let s = raw?;
        if is_exact_redacted_output_marker(s.trim()) {
            saw_exact_marker = true;
            return None;
        }
        summarize_json_string_field(s, depth + 1, false)
    };
    let clean_tool = clean_part(tool);
    let clean_server = clean_part(server);
    match (clean_server, clean_tool) {
        (Some(srv), Some(t)) => Some(format!("{srv}/{t}")),
        (None, Some(t)) => Some(t),
        (Some(srv), None) => Some(srv),
        (None, None) => {
            (for_output && saw_exact_marker).then(|| REDACTED_OUTPUT_NOTICE.to_string())
        }
    }
}

fn summarize_json_value(val: &serde_json::Value, for_output: bool) -> Option<String> {
    summarize_json_value_depth(val, 0, for_output)
}

fn summarize_json_string_field(raw: &str, depth: usize, for_output: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_exact_redacted_output_marker(trimmed) {
        return for_output.then(|| REDACTED_OUTPUT_NOTICE.to_string());
    }
    if looks_like_json_blob(trimmed) {
        return serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|inner| summarize_json_value_depth(&inner, depth + 1, for_output));
    }
    first_meaningful_line(trimmed)
}

fn summarize_json_value_depth(
    val: &serde_json::Value,
    depth: usize,
    for_output: bool,
) -> Option<String> {
    if depth >= 5 {
        return None;
    }
    match val {
        serde_json::Value::String(s) => summarize_json_string_field(s, depth, for_output),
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
                    .and_then(|s| summarize_json_string_field(s, depth, for_output))
                {
                    return Some(text);
                }
            }
            if let Some(changes) = map.get("changes").and_then(serde_json::Value::as_array)
                && let Some(summary) = summarize_file_changes_slice_mode(changes, depth, for_output)
            {
                return Some(summary);
            }
            if let Some(target) = format_mcp_target_mode(
                map.get("server").and_then(serde_json::Value::as_str),
                map.get("tool").and_then(serde_json::Value::as_str),
                depth,
                for_output,
            ) {
                return Some(target);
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
        AssistantMessageFields, ItemRecord, Session, SessionStatus, ToolKind, ToolOutput,
        TranscriptUserInput, Turn, UserMessageFields,
    };

    #[test]
    fn quota_replies_from_the_previous_connection_are_ignored() {
        for message in [
            BackendMsg::StatusBarSessionUsageLoaded {
                connection: 3,
                session_id: "same-session-id".into(),
                conversation_id: None,
                result: Ok(Default::default()),
            },
            BackendMsg::UsageSessionLoaded {
                connection: 3,
                session_id: "same-session-id".into(),
                request_gen: 1,
                from: None,
                to: None,
                result: Ok(Default::default()),
            },
            BackendMsg::SessionCompacted {
                connection: 3,
                session_id: "same-session-id".into(),
                request_seq: 1,
                result: Ok(()),
            },
            BackendMsg::SessionCompactionPolicyPatched {
                connection: 3,
                session_id: "same-session-id".into(),
                result: Ok(Default::default()),
            },
            BackendMsg::ProviderAccountsLoaded(3, 1, Err("server A".into())),
            BackendMsg::UsageLimitsLoaded(3, 1, Err("server A".into())),
            BackendMsg::UsageServerLimitsLoaded(3, 1, Err("server A".into())),
            BackendMsg::UsageBudgetsLoaded {
                connection: 3,
                request_gen: 1,
                result: Err("server A".into()),
            },
            BackendMsg::UsageSettingsLoaded {
                connection: 3,
                request_gen: 1,
                saved: false,
                result: Err("server A".into()),
            },
            BackendMsg::UsageProjectLoaded {
                connection: 3,
                request_gen: 1,
                project_id: "proj-a".into(),
                result: Err("server A".into()),
            },
            BackendMsg::UsageRefreshFinished(3, 1, Ok(())),
            BackendMsg::ProviderAccountActionResult(3, 1, Ok(())),
            BackendMsg::AccountLoginCommandLoaded(3, 1, Err("server A".into())),
            BackendMsg::DismissAccountLoginCommand(3, 1),
            BackendMsg::OpenAddAccountModal(3),
            BackendMsg::CloseAddAccountModal(3),
            map_realtime_notice_to_backend_msg(
                RealtimeNotice::ProviderLimitReached(ProviderLimitReachedNotice {
                    session_id: "same-session-id".into(),
                    provider: "codex".into(),
                    project_id: None,
                    model: None,
                    role: "agent".into(),
                    message: "limit".into(),
                    resets_at: None,
                    last_prompt: "private to A".into(),
                }),
                3,
            )
            .unwrap(),
        ] {
            assert!(message.is_from_previous_quota_connection(4));
            assert!(!message.is_from_previous_quota_connection(3));
        }
    }

    #[test]
    fn open_af_review_status_dispatches_only_when_parallel_review_capability_available() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            CapabilityUnavailableReason,
        };
        use std::collections::BTreeMap;

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime, tx);
        let connection = backend.connection_generation();
        let with_parallel_review = |state: CapabilityState| Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(CapabilityId::AfParallelReview.id().to_string(), state)]),
            ..Default::default()
        };
        let disabled = with_parallel_review(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        });
        let enabled = with_parallel_review(CapabilityState::Available);

        assert!(!backend.open_af_review_status(None, connection, "p-none".into()));
        assert!(!backend.open_af_review_status(Some(&disabled), connection, "p-off".into()));
        assert!(rx.try_recv().is_err());

        assert!(backend.open_af_review_status(Some(&enabled), connection, "p-on".into()));
        match rx.try_recv() {
            Ok(BackendMsg::AfReviewStatusLoaded {
                connection: got_connection,
                project_id,
                request_seq,
                result: Err(_),
            }) => {
                assert_eq!(got_connection, connection);
                assert_eq!(project_id, "p-on");
                assert_eq!(request_seq, None);
            }
            _ => panic!("enabled parallel review must dispatch a review status load"),
        }
        assert!(rx.try_recv().is_err());

        let policy_req = desk_protocol::UpdateAfReviewPolicyRequest {
            project_id: "p-on".into(),
            revision: Some("rev-1".into()),
            policy: desk_protocol::ReviewPolicy {
                revision: Some("rev-1".into()),
                parallel: true,
                max_rounds: 2,
                slots: vec![desk_protocol::ReviewSlot {
                    id: "slot-1".into(),
                    primary: desk_protocol::ReviewCandidate {
                        provider: "claude".into(),
                        account_id: "acc-1".into(),
                        model: None,
                        effort: None,
                    },
                    backups: vec![],
                }],
            },
        };
        assert!(!backend.update_af_review_policy(None, connection, policy_req.clone(), Some(7)));
        assert!(!backend.update_af_review_policy(
            Some(&disabled),
            connection,
            policy_req.clone(),
            Some(7)
        ));
        assert!(rx.try_recv().is_err());
        assert!(backend.update_af_review_policy(Some(&enabled), connection, policy_req, Some(7)));
        assert!(matches!(
            rx.try_recv(),
            Ok(BackendMsg::AfReviewPolicySaved {
                project_id,
                request_seq: Some(7),
                ..
            }) if project_id == "p-on"
        ));

        let floor_req = desk_protocol::UpdateAfReviewFloorRequest {
            project_id: "p-on".into(),
            floor: "single".into(),
            confirm: true,
        };
        assert!(!backend.set_af_review_floor_gated(None, connection, floor_req.clone(), Some(9)));
        assert!(!backend.set_af_review_floor_gated(
            Some(&disabled),
            connection,
            floor_req.clone(),
            Some(9)
        ));
        assert!(rx.try_recv().is_err());
        assert!(backend.set_af_review_floor_gated(Some(&enabled), connection, floor_req, Some(9)));
        assert!(matches!(
            rx.try_recv(),
            Ok(BackendMsg::AfReviewFloorSaved {
                project_id,
                request_seq: Some(9),
                ..
            }) if project_id == "p-on"
        ));
    }

    #[test]
    fn secret_request_answer_is_never_sent_to_a_replacement_connection() {
        use crate::secret_request_card::{SecretRequestGate, SecretRequests};

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let client = DeskClient::new(DeskConfig::new(server, "t".repeat(32)).unwrap()).unwrap();
        let answer = |generation: u64| {
            let gate = SecretRequestGate {
                connected: true,
                visible: true,
                ..SecretRequestGate::default()
            };
            let mut card = SecretRequests::default();
            let load = card.sync(Some("s-1"), generation, gate, None).unwrap();
            let request = serde_json::from_value(serde_json::json!({
                "requestId": "a",
                "sessionId": "s-1",
                "turnId": "turn-a",
                "label": "배포 키",
                "reason": "",
                "fields": [{ "name": "key", "label": "API 키" }],
                "status": "pending",
                "templateId": "af.secret.request"
            }))
            .unwrap();
            card.loaded(&load, Ok(vec![request]));
            let (ticket, answer) = card.begin_decline().unwrap();
            assert_eq!(ticket.connection_generation, generation);
            backend.answer_secret_request(ticket, answer);
            runtime.block_on(async {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            });
            listener.accept().is_ok()
        };
        let old = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let new = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        assert!(!answer(old));
        assert!(rx.try_recv().is_err());
        assert!(answer(new));
    }

    #[test]
    fn quota_race_stale_delete_does_not_acquire_replacement_client_and_older_reads_are_ignored() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime, tx);
        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:12345", "t".repeat(32)).unwrap())
                .unwrap();
        let a = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let b = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        backend.delete_provider_account(a, "same-id-on-both-servers".into());
        assert_eq!(backend.quota_requests.action.load(Ordering::Acquire), 0);
        assert!(!backend.probe_provider_account(a, "default:agy".into()));
        assert_eq!(backend.quota_requests.action.load(Ordering::Acquire), 0);
        assert!(!backend.fetch_setup_status(a, true));
        assert_eq!(backend.quota_requests.setup.load(Ordering::Acquire), 0);
        assert!(!backend.refresh_all_provider_usage(a, desk_protocol::ProviderRegistry::default()));
        assert!(backend.client_for_view(a).is_none());
        assert!(backend.client_for_view(b).is_some());
        for stream in [
            &backend.quota_requests.accounts,
            &backend.quota_requests.limits,
            &backend.quota_requests.report,
            &backend.quota_requests.refresh,
            &backend.quota_requests.login,
        ] {
            assert_eq!(backend.quota_request(b, stream).unwrap().0, 1);
            assert_eq!(backend.quota_request(b, stream).unwrap().0, 2);
        }
        for request in [2, 1] {
            for message in [
                BackendMsg::ProviderAccountsLoaded(b, request, Err("accounts".into())),
                BackendMsg::UsageLimitsLoaded(b, request, Err("limits".into())),
                BackendMsg::UsageServerLimitsLoaded(b, request, Err("report".into())),
                BackendMsg::UsageRefreshFinished(b, request, Ok(())),
                BackendMsg::AccountLoginCommandLoaded(b, request, Err("login".into())),
            ] {
                assert_eq!(backend.superseded_quota_request(&message), request == 1);
            }
        }
    }

    #[tokio::test]
    async fn workflow_progress_ordinary_settings_order_is_per_connection() {
        let mut queue = SettingsOrder::default();
        let first = queue.reserve(1);
        let mut second = queue.reserve(1);
        let mut replacement = queue.reserve(2);
        assert!(second.previous.is_some());
        assert!(replacement.previous.is_none());
        replacement.wait().await;
        drop(first);
        second.wait().await;
    }

    #[tokio::test]
    async fn workflow_progress_settings_order_runs_reserved_turns_in_issue_order_when_tasks_start_reversed()
     {
        let mut queue = SettingsOrder::default();
        let mut first = queue.reserve(1);
        let mut second = queue.reserve(1);
        let (second_started_tx, second_started_rx) = tokio::sync::oneshot::channel();
        let log = Arc::new(Mutex::new(Vec::new()));

        let second_log = Arc::clone(&log);
        let second_task = tokio::spawn(async move {
            let _ = second_started_tx.send(());
            second.wait().await;
            second_log.lock().expect("order log").push(2u8);
        });

        second_started_rx.await.unwrap();
        tokio::task::yield_now().await;
        assert!(log.lock().expect("order log").is_empty());

        let first_log = Arc::clone(&log);
        let first_task = tokio::spawn(async move {
            first.wait().await;
            first_log.lock().expect("order log").push(1u8);
        });

        first_task.await.unwrap();
        second_task.await.unwrap();
        assert_eq!(*log.lock().expect("order log"), vec![1, 2]);
    }

    #[test]
    fn backend_manual_probe_sends_manual_refresh_and_emits_started_and_result() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);

        runtime.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();

            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                let header_end = loop {
                    let n = stream.read(&mut chunk).await.unwrap();
                    assert!(n > 0);
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos;
                    }
                };
                let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let body_start = header_end + 4;
                while buf.len() < body_start + content_len {
                    let n = stream.read(&mut chunk).await.unwrap();
                    assert!(n > 0);
                    buf.extend_from_slice(&chunk[..n]);
                }
                let body =
                    String::from_utf8_lossy(&buf[body_start..body_start + content_len]).into_owned();
                let req_line = headers.lines().next().unwrap_or("");
                assert_eq!(
                    req_line,
                    "POST /api/provider-accounts/default:agy/probe?refresh=manual HTTP/1.1"
                );
                let parsed_body: serde_json::Value = serde_json::from_str(&body).unwrap();
                assert_eq!(parsed_body, serde_json::json!({ "refresh": "manual" }));

                let resp_body = serde_json::json!({
                    "account": {
                        "id": "default:agy",
                        "providerKind": "agy",
                        "label": "Antigravity (기본)",
                        "authMode": "subscription_cli",
                        "profileIsolation": "host_default",
                        "enabled": true,
                        "priority": 0,
                        "createdAt": "2026-12-01T00:00:00Z",
                        "updatedAt": "2026-12-01T00:00:00Z"
                    },
                    "status": {
                        "accountId": "default:agy",
                        "authState": "ready"
                    }
                })
                .to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            });

            let client = DeskClient::new(
                DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).unwrap(),
            )
            .unwrap();
            let gen_id = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

            assert!(backend.probe_provider_account(gen_id, "default:agy".to_string()));

            let first = rx.recv().await.unwrap();
            assert!(matches!(
                first,
                BackendMsg::ProviderAccountProbeStarted(g, 1, ref id) if g == gen_id && id == "default:agy"
            ));
            let second = rx.recv().await.unwrap();
            assert!(matches!(
                second,
                BackendMsg::ProviderAccountActionResult(g, 1, Ok(())) if g == gen_id
            ));

            server.await.unwrap();
        });
    }

    use tokio::net::{TcpListener, TcpStream};

    async fn settings_http(listener: &TcpListener, route: &str) -> (TcpStream, serde_json::Value) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line.trim_end(), format!("{route} HTTP/1.1"));
        let mut len = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                len = value.trim().parse().unwrap();
            }
        }
        let mut bytes = vec![0; len];
        reader.read_exact(&mut bytes).await.unwrap();
        let body = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (socket, body)
    }

    async fn settings_reply(mut socket: TcpStream, status: &str, body: &str) {
        use tokio::io::AsyncWriteExt;
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    }

    #[test]
    fn fetch_network_bundle_keeps_network_when_tailscale_and_probe_fail() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let client =
                    DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
                let server = tokio::spawn(async move {
                    use tokio::io::AsyncReadExt;
                    for _ in 0..3 {
                        let (mut socket, _) = listener.accept().await.unwrap();
                        let mut buf = vec![0u8; 4096];
                        let n = socket.read(&mut buf).await.unwrap();
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let line = req.lines().next().unwrap_or_default();
                        if line.starts_with("GET /api/network/tailscale/probe ") {
                            settings_reply(socket, "503 Unavailable", "{}").await;
                        } else if line.starts_with("GET /api/network/tailscale ") {
                            settings_reply(
                                socket,
                                "503 Unavailable",
                                r#"{"error":{"message":"tailscale down"}}"#,
                            )
                            .await;
                        } else if line.starts_with("GET /api/network ") {
                            settings_reply(socket, "200 OK", r#"{"enabled":true,"port":4880}"#)
                                .await;
                        } else {
                            panic!("unexpected request: {line}");
                        }
                    }
                });
                let bundle = fetch_network_bundle(&client).await.unwrap();
                server.await.unwrap();
                assert!(bundle.network.enabled);
                assert_eq!(bundle.network.port, 4880);
                assert!(bundle.tailscale.is_none());
                assert!(bundle.tailscale_error.is_some());
                assert!(bundle.vpn_probe.is_none());
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn workflow_save_late_http_ack_cannot_patch_or_clear_the_replacement_modal() {
        use crate::features::workflows::af_workflow_modal::AfWorkflowModalState;

        async fn install(backend: &BackendController) -> (TcpListener, u64) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let client = DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
            let connection =
                install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
            (listener, connection)
        }

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let project = "same-project";
                let id = "core-stage1-custom";
                let put = "PUT /api/af/compositions/core-stage1-custom";
                let get = "GET /api/af/compositions?project=same-project";
                let ack = |sha| serde_json::json!({
                    "id": id, "selector": id, "relPath": format!(".agent-flow/compositions/{id}.yaml"),
                    "sha256": sha, "check": {"ok": true, "errors": []}
                }).to_string();
                let submit = |connection, provider| {
                    let mut modal = AfWorkflowModalState::default();
                    modal.set_capabilities(Some(desk_protocol::Capabilities {
                        schema: desk_protocol::CAPABILITIES_SCHEMA,
                        items: std::collections::BTreeMap::from([(
                            desk_protocol::CapabilityId::AfStageModels.id().to_string(),
                            desk_protocol::CapabilityState::Available,
                        )]),
                        ..Default::default()
                    }));
                    modal.reset_for_project(connection, project.into(), project.into());
                    modal.clone_builtin_template("core-stage1");
                    modal.select_default_provider(Some(provider));
                    let (save, req) = modal.begin_save().unwrap();
                    backend.save_af_composition(save, req, modal.registry.clone());
                    modal
                };

                let (a, first) = install(&backend).await;
                let _old_modal = submit(first, "claude");
                let (a_save, body) = settings_http(&a, put).await;
                assert_eq!(body["project"], project);
                backend.list_af_compositions(first, project.into());
                let (a_list, _) = settings_http(&a, get).await;

                let (b, current) = install(&backend).await;
                let mut modal = submit(current, "codex");
                let (b_save, body) = settings_http(&b, put).await;
                assert_eq!(body["project"], project);
                backend.list_af_compositions(current, project.into());
                let (b_list, _) = settings_http(&b, get).await;
                modal.select_default_provider(Some("agy"));
                settings_reply(a_save, "200 OK", &ack("a-sha")).await;
                let late = rx.recv().await.unwrap();
                assert!(late.is_from_previous_quota_connection(current));
                let BackendMsg::AfCompositionSaved { save, project_id, result, default_error } = late else {
                    panic!("expected A's save acknowledgement")
                };
                assert!(matches!(result.as_deref(), Ok(AfSaveCompositionOutcome::Saved(_))));
                assert!(!modal.apply_save_result(&project_id, save, result.map(|r| *r), default_error));
                assert!(modal.busy && modal.selected_is_new_draft);
                assert!(modal.expected_sha256.is_none());
                assert_eq!(modal.model_default_provider.as_deref(), Some("agy"));

                let list = serde_json::json!({"project": project, "kit": {}}).to_string();
                settings_reply(a_list, "200 OK", &list).await;
                let late = rx.recv().await.unwrap();
                assert!(late.is_from_previous_quota_connection(current));
                let BackendMsg::AfCompositionsLoaded { connection, project_id, request, result: Ok(_) } = late else {
                    panic!("expected A's list acknowledgement")
                };
                assert!(!backend.finish_composition_list(connection, &project_id, request));
                settings_reply(b_list, "200 OK", &list).await;
                let BackendMsg::AfCompositionsLoaded { connection, project_id, request, result: Ok(list) } = rx.recv().await.unwrap() else {
                    panic!("expected B's list acknowledgement")
                };
                assert!(backend.finish_composition_list(connection, &project_id, request));
                modal.apply_list_response(*list);
                assert!(modal.busy && modal.selected_is_new_draft);
                assert!(
                    tokio::time::timeout(Duration::from_millis(50), b.accept()).await.is_err(),
                    "A's acknowledgement issued a request to B before B acknowledged its own save"
                );

                settings_reply(b_save, "200 OK", &ack("b-sha")).await;
                let (patch, body) = settings_http(&b, "PATCH /api/settings").await;
                assert_eq!(body, serde_json::json!({"af": {"workflowDefaults": {
                    "core-stage1-custom": {"provider": "codex", "model": null, "effort": null}
                }}}));
                settings_reply(patch, "200 OK", "{}").await;
                let BackendMsg::AfCompositionSaved { save, project_id, result, default_error } = rx.recv().await.unwrap() else {
                    panic!("expected B's save acknowledgement")
                };
                assert!(default_error.is_none());
                assert!(modal.apply_save_result(&project_id, save, result.map(|r| *r), default_error));
                assert_eq!(modal.expected_sha256.as_deref(), Some("b-sha"));
                assert_eq!(modal.workflow_defaults[id].provider.as_deref(), Some("codex"));
                assert!(modal.model_default_dirty);
                assert_eq!(modal.model_default_provider.as_deref(), Some("agy"));
            }).await.unwrap();
        });
    }

    #[test]
    fn save_af_workflow_model_defaults_patches_settings_refreshes_snapshot_and_notifies() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = server.local_addr().unwrap();
                let client = DeskClient::new(
                    DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).unwrap(),
                )
                .unwrap();
                let connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
                let default = AfWorkflowModelDefault {
                    provider: Some("agy".into()),
                    model: Some("gemini-4-neon-high".into()),
                    effort: None,
                    steps: HashMap::new(),
                };
                let patch = serde_json::json!({
                    "af": {
                        "workflowDefaults": {
                            "core-stage1": {
                                "provider": "agy",
                                "model": "gemini-4-neon-high",
                                "effort": null
                            }
                        }
                    }
                });
                backend.save_af_workflow_model_defaults(
                    connection,
                    vec!["core-stage1".into()],
                    Some(default.clone()),
                    false,
                    patch.clone(),
                );
                let (patch_stream, body) = settings_http(&server, "PATCH /api/settings").await;
                assert_eq!(body, patch);
                settings_reply(patch_stream, "200 OK", "{}").await;

                let (snap_stream, _) = settings_http(&server, "GET /api/snapshot").await;
                settings_reply(
                    snap_stream,
                    "200 OK",
                    r#"{"seq":1,"projects":[],"sessions":[],"inbox":[]}"#,
                )
                .await;

                let mut got_patched = false;
                for _ in 0..4 {
                    let msg = rx.recv().await.unwrap();
                    if let BackendMsg::AfWorkflowModelDefaultsPatched {
                        connection: msg_conn,
                        keys,
                        default: msg_default,
                        apply_all,
                        result,
                    } = msg
                    {
                        assert_eq!(msg_conn, connection);
                        assert_eq!(keys, vec!["core-stage1".to_string()]);
                        assert_eq!(msg_default, Some(default.clone()));
                        assert!(!apply_all);
                        assert!(result.is_ok());
                        got_patched = true;
                        break;
                    }
                }
                assert!(
                    got_patched,
                    "expected AfWorkflowModelDefaultsPatched message"
                );
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn save_af_workflow_model_defaults_fails_fast_when_disconnected_or_stale() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        let default = AfWorkflowModelDefault {
            provider: Some("agy".into()),
            model: Some("gemini-4-neon-high".into()),
            effort: None,
            steps: HashMap::new(),
        };
        let patch = serde_json::json!({
            "af": {
                "workflowDefaults": {
                    "core-stage1": {
                        "provider": "agy",
                        "model": "gemini-4-neon-high"
                    }
                }
            }
        });

        backend.save_af_workflow_model_defaults(
            1,
            vec!["core-stage1".into()],
            Some(default.clone()),
            false,
            patch.clone(),
        );
        match rx.try_recv().expect("expected disconnected fail-fast msg") {
            BackendMsg::AfWorkflowModelDefaultsPatched {
                connection,
                keys,
                default: msg_default,
                apply_all,
                result,
            } => {
                assert_eq!(connection, 1);
                assert_eq!(keys, vec!["core-stage1".to_string()]);
                assert_eq!(msg_default, Some(default.clone()));
                assert!(!apply_all);
                assert_eq!(result.unwrap_err(), "Nara 서버에 연결되지 않았습니다.");
            }
            _ => panic!("unexpected backend message"),
        }

        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:1", "t".repeat(32)).unwrap())
                .unwrap();
        let active_connection =
            install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let stale_connection = active_connection + 1;

        backend.save_af_workflow_model_defaults(
            stale_connection,
            vec!["core-stage1".into()],
            Some(default),
            true,
            patch,
        );
        match rx
            .try_recv()
            .expect("expected stale-generation fail-fast msg")
        {
            BackendMsg::AfWorkflowModelDefaultsPatched {
                connection,
                apply_all,
                result,
                ..
            } => {
                assert_eq!(connection, stale_connection);
                assert!(apply_all);
                assert_eq!(result.unwrap_err(), "Nara 서버에 연결되지 않았습니다.");
            }
            _ => panic!("unexpected backend message"),
        }
    }

    #[test]
    fn save_af_workflow_model_defaults_serializes_back_to_back_saves_across_snapshot_and_notify() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = server.local_addr().unwrap();
                let client = DeskClient::new(
                    DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).unwrap(),
                )
                .unwrap();
                let connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

                let first_default = AfWorkflowModelDefault {
                    provider: Some("agy".into()),
                    model: Some("gemini-4-neon-high".into()),
                    effort: None,
                    steps: HashMap::new(),
                };
                let first_patch = serde_json::json!({
                    "af": { "workflowDefaults": { "core-stage1": { "provider": "agy" } } }
                });
                let second_default = AfWorkflowModelDefault {
                    provider: Some("codex".into()),
                    model: Some("gpt-6.1-sol".into()),
                    effort: Some("high".into()),
                    steps: HashMap::new(),
                };
                let second_patch = serde_json::json!({
                    "af": { "workflowDefaults": { "core-stage1": { "provider": "codex" } } }
                });

                backend.save_af_workflow_model_defaults(
                    connection,
                    vec!["core-stage1".into()],
                    Some(first_default.clone()),
                    false,
                    first_patch.clone(),
                );
                backend.save_af_workflow_model_defaults(
                    connection,
                    vec!["core-stage1".into()],
                    Some(second_default.clone()),
                    false,
                    second_patch.clone(),
                );

                let (patch_a, body_a) = settings_http(&server, "PATCH /api/settings").await;
                assert_eq!(body_a, first_patch);
                settings_reply(patch_a, "200 OK", "{}").await;

                let (snap_a, _) = settings_http(&server, "GET /api/snapshot").await;
                settings_reply(
                    snap_a,
                    "200 OK",
                    r#"{"seq":1,"projects":[],"sessions":[],"inbox":[]}"#,
                )
                .await;

                let mut seen_a = false;
                for _ in 0..4 {
                    if let BackendMsg::AfWorkflowModelDefaultsPatched {
                        default, result, ..
                    } = rx.recv().await.unwrap()
                    {
                        assert!(result.is_ok());
                        assert_eq!(default, Some(first_default.clone()));
                        seen_a = true;
                        break;
                    }
                }
                assert!(
                    seen_a,
                    "expected first AfWorkflowModelDefaultsPatched before second save"
                );

                let (patch_b, body_b) = settings_http(&server, "PATCH /api/settings").await;
                assert_eq!(body_b, second_patch);
                settings_reply(patch_b, "200 OK", "{}").await;

                let (snap_b, _) = settings_http(&server, "GET /api/snapshot").await;
                settings_reply(
                    snap_b,
                    "200 OK",
                    r#"{"seq":2,"projects":[],"sessions":[],"inbox":[]}"#,
                )
                .await;

                let mut seen_b = false;
                for _ in 0..4 {
                    if let BackendMsg::AfWorkflowModelDefaultsPatched {
                        default, result, ..
                    } = rx.recv().await.unwrap()
                    {
                        assert!(result.is_ok());
                        assert_eq!(default, Some(second_default.clone()));
                        seen_b = true;
                        break;
                    }
                }
                assert!(seen_b, "expected second AfWorkflowModelDefaultsPatched");
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn workflow_save_list_results_only_advance_the_latest_request_for_that_project() {
        let mut lists = CompositionListRequests::default();
        let first = lists.begin(3, "project");
        let other = lists.begin(3, "other");
        let latest = lists.begin(3, "project");
        assert!(!lists.finish(3, "project", first));
        assert!(lists.finish(3, "other", other));
        assert!(lists.finish(3, "project", latest));
        assert!(!lists.finish(3, "project", first));
    }

    #[test]
    fn workflow_progress_settings_get_waits_for_the_patch_http_ack() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let client =
                    DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
                let connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
                assert!(backend.update_factory_settings(connection, Some(true), None));
                let (patch, body) = settings_http(&listener, "PATCH /api/settings").await;
                assert_eq!(body, serde_json::json!({"factory":{"enabled":true}}));
                backend.refresh_factory_settings();
                assert!(
                    tokio::time::timeout(Duration::from_millis(30), listener.accept())
                        .await
                        .is_err(),
                    "GET reached the server during an uncommitted PATCH"
                );
                let saved = r#"{"factory":{"enabled":true}}"#;
                settings_reply(patch, "200 OK", saved).await;
                settings_reply(
                    settings_http(&listener, "GET /api/settings").await.0,
                    "200 OK",
                    saved,
                )
                .await;
                for expected in [false, true] {
                    let BackendMsg::FactorySettingsLoaded {
                        connection,
                        request,
                        result,
                    } = rx.recv().await.unwrap()
                    else {
                        panic!("expected factory settings")
                    };
                    assert!(result.unwrap().enabled);
                    assert_eq!(
                        backend.accepts_factory_settings(connection, request),
                        expected
                    );
                }
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn workflow_progress_settings_requests_follow_issue_order_when_spawned_tasks_run_reversed() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = Arc::new(BackendController::new(runtime.clone(), tx));
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let probe_order = Arc::new(Mutex::new(Vec::new()));
                let probe_for_worker = Arc::clone(&probe_order);
                let probe_runtime = Arc::clone(&runtime);
                let (first_probe, second_probe) = runtime
                    .spawn(async move {
                        let first_log = Arc::clone(&probe_for_worker);
                        let second_log = Arc::clone(&probe_for_worker);
                        let first = probe_runtime.spawn(async move {
                            first_log.lock().expect("probe order").push(1u8);
                        });
                        let second = probe_runtime.spawn(async move {
                            second_log.lock().expect("probe order").push(2u8);
                        });
                        (first, second)
                    })
                    .await
                    .unwrap();
                first_probe.await.unwrap();
                second_probe.await.unwrap();
                assert_eq!(
                    *probe_order.lock().expect("probe order"),
                    vec![2, 1],
                    "single-worker multi-thread runtime must poll LIFO-spawned tasks in reverse order"
                );

                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let client =
                    DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
                let connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

                let issuer_backend = Arc::clone(&backend);
                runtime
                    .spawn(async move {
                        assert!(issuer_backend.update_factory_settings(
                            connection,
                            Some(true),
                            None,
                        ));
                        issuer_backend.refresh_factory_settings();
                        assert!(issuer_backend.update_factory_settings(
                            connection,
                            Some(false),
                            None,
                        ));
                    })
                    .await
                    .unwrap();

                let (first_patch, first_body) =
                    settings_http(&listener, "PATCH /api/settings").await;
                assert_eq!(first_body, serde_json::json!({"factory":{"enabled":true}}));
                assert!(
                    tokio::time::timeout(Duration::from_millis(30), listener.accept())
                        .await
                        .is_err(),
                    "subsequent settings request reached the server before the first PATCH ack"
                );
                let enabled_body = r#"{"factory":{"enabled":true}}"#;
                settings_reply(first_patch, "200 OK", enabled_body).await;

                let (get, _) = settings_http(&listener, "GET /api/settings").await;
                assert!(
                    tokio::time::timeout(Duration::from_millis(30), listener.accept())
                        .await
                        .is_err(),
                    "second PATCH reached the server before the GET ack"
                );
                settings_reply(get, "200 OK", enabled_body).await;

                let (second_patch, second_body) =
                    settings_http(&listener, "PATCH /api/settings").await;
                assert_eq!(
                    second_body,
                    serde_json::json!({"factory":{"enabled":false}})
                );
                let disabled_body = r#"{"factory":{"enabled":false}}"#;
                settings_reply(second_patch, "200 OK", disabled_body).await;

                for (expected_enabled, expected_accepted) in
                    [(true, false), (true, false), (false, true)]
                {
                    let BackendMsg::FactorySettingsLoaded {
                        connection: msg_connection,
                        request,
                        result,
                    } = rx.recv().await.unwrap()
                    else {
                        panic!("expected factory settings")
                    };
                    assert_eq!(msg_connection, connection);
                    assert_eq!(result.unwrap().enabled, expected_enabled);
                    assert_eq!(
                        backend.accepts_factory_settings(msg_connection, request),
                        expected_accepted
                    );
                }
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn factory_stop_bypasses_pending_settings_get_patch_and_snapshot() {
        use crate::ui_components::factory_stop::{FactoryCommand, FactoryRequest};
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let client = DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
                let connection = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
                let stop = async |sequence| {
                    let request = FactoryRequest { connection, sequence, command: FactoryCommand::Stop };
                    assert!(backend.request_factory_control(request));
                    let (post, body) = settings_http(&listener, "POST /api/factory/kill-switch").await;
                    assert_eq!(body, serde_json::json!({"active":true}));
                    let saved = serde_json::json!({"ok":true,"killSwitch":true,"revision":sequence});
                    settings_reply(post, "200 OK", &saved.to_string()).await;
                    let BackendMsg::KillSwitchUpdated { request: ack, response } = rx.recv().await.unwrap() else { panic!("missing stop acknowledgement") };
                    assert_eq!(ack, request);
                    assert_eq!(response.unwrap(), KillSwitchResponse { ok: true, kill_switch: true, revision: sequence });
                };
                let read = FactoryRequest { connection, sequence: 1, command: FactoryCommand::Read };
                assert!(backend.request_factory_control(read));
                let discovery = settings_http(&listener, "GET /api/factory/kill-switch").await.0;
                backend.refresh_settings_document();
                let get = settings_http(&listener, "GET /api/settings").await.0;
                stop(2).await;
                settings_reply(get, "503 Unavailable", "{}").await;
                assert!(matches!(
                    rx.recv().await.unwrap(),
                    BackendMsg::SettingsDocumentLoaded {
                        connection: c,
                        from_patch: false,
                        result: Err(_),
                        ..
                    } if c == connection
                ));
                stop(3).await;
                let patch_body = serde_json::json!({"automations":{"enabled":true}});
                backend.patch_settings_document(connection, patch_body.clone());
                let (patch, body) = settings_http(&listener, "PATCH /api/settings").await;
                assert_eq!(body, patch_body);
                stop(4).await;
                settings_reply(patch, "200 OK", &body.to_string()).await;
                let snapshot = settings_http(&listener, "GET /api/snapshot").await.0;
                stop(5).await;
                settings_reply(snapshot, "200 OK", r#"{"seq":7,"runner":{"state":"disconnected"},"settings":{"factory":{"killSwitch":false}}}"#).await;
                let BackendMsg::ConnectionSnapshotUpdated(c, state) = rx.recv().await.unwrap() else { panic!("missing snapshot") };
                assert_eq!(c, connection);
                assert_eq!(state.last_seq, 7);
                assert!(matches!(
                    rx.recv().await.unwrap(),
                    BackendMsg::SettingsDocumentLoaded {
                        connection: c,
                        from_patch: true,
                        result: Ok(doc),
                        ..
                    } if c == connection && doc.automations.enabled
                ));
                settings_reply(discovery, "200 OK", r#"{"ok":true,"killSwitch":false,"revision":0}"#).await;
                let BackendMsg::KillSwitchUpdated { request, response } = rx.recv().await.unwrap() else { panic!("missing discovery") };
                assert_eq!(request, read);
                assert!(!response.unwrap().kill_switch);
            }).await.unwrap();
        });
    }

    #[test]
    fn factory_stop_conflicting_resume_reads_current_revision_without_retrying() {
        use crate::ui_components::factory_stop::{FactoryCommand, FactoryRequest};
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime.clone(), tx);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let client =
                    DeskClient::new(DeskConfig::new(url, "t".repeat(32)).unwrap()).unwrap();
                let old_connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
                let connection =
                    install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
                let request = FactoryRequest {
                    connection,
                    sequence: 6,
                    command: FactoryCommand::Resume(4),
                };
                assert!(!backend.request_factory_control(FactoryRequest {
                    connection: old_connection,
                    ..request
                }));
                assert!(backend.request_factory_control(request));
                let (resume, body) =
                    settings_http(&listener, "POST /api/factory/kill-switch").await;
                assert_eq!(
                    body,
                    serde_json::json!({"active":false,"expectedRevision":4})
                );
                settings_reply(resume, "409 Conflict", "{}").await;
                let read = settings_http(&listener, "GET /api/factory/kill-switch")
                    .await
                    .0;
                settings_reply(
                    read,
                    "200 OK",
                    r#"{"ok":true,"killSwitch":true,"revision":5}"#,
                )
                .await;
                let BackendMsg::KillSwitchUpdated {
                    request: completed,
                    response,
                } = rx.recv().await.unwrap()
                else {
                    panic!("missing conflict readback")
                };
                assert_eq!(completed, request);
                assert_eq!(
                    response.unwrap(),
                    KillSwitchResponse {
                        ok: true,
                        kill_switch: true,
                        revision: 5
                    }
                );
            })
            .await
            .unwrap();
        });
    }

    fn sample_session() -> Session {
        Session {
            service_tier: None,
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
            account_id: None,
            autonomy: None,
            effective_autonomy: None,
            limit_resume: None,
            status: SessionStatus::Idle,
            cwd: "/tmp/repo".to_string(),
            worktree_path: None,
            branch: None,
            base_branch: None,
            runner_id: None,
            root_thread_id: None,
            forked_from: None,
            archived_at: None,
            pinned_at: None,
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
    fn subagent_projection_keeps_parent_autonomy_and_stops_only_the_controllable_child() {
        use serde_json::json;

        let mut session = sample_session();
        session.autonomy = Some("supervised".to_string());
        let child = |id: &str, controllable: bool| {
            let mut v = json!({"kind":"subagent","id":id,"status":"in_progress","childThreadId":format!("child-{id}"),"description":format!("작업 {id}")});
            if controllable {
                v["controllable"] = json!(true);
                v["controlId"] = json!(format!("ctl-{id}"));
            } else {
                v["controllable"] = json!(true);
                v["controlSessionId"] = json!("legacy");
            }
            make_record("t1", 1, serde_json::from_value(v).unwrap())
        };
        let snap = SessionSnapshot {
            seq: 1,
            session,
            project_archived: false,
            threads: vec![],
            turns: vec![],
            items: vec![
                child("a", true),
                child("b", false),
                make_record(
                    "t1",
                    2,
                    serde_json::from_value(json!({"kind":"assistant_message","id":"m1","text":"부모 결과","status":"completed"})).unwrap(),
                ),
            ],
            work_items: vec![],
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };
        let projection = build_subagent_projection(&snap);
        assert_eq!(
            projection.parent_autonomy,
            desk_protocol::SubagentAutonomyLevel::Supervised
        );
        assert_eq!(
            projection.provider_support,
            desk_protocol::LiveStreamSupport::Unknown
        );
        assert_eq!(projection.parent_final_result.as_deref(), Some("부모 결과"));
        let mut coord = desk_protocol::SubagentControlCoordinator::from_projection(projection);
        let ctx = desk_protocol::SubagentStopContext {
            session_id: "sess-1".to_string(),
            parent_thread_id: coord.projection().root_thread_id.clone(),
            parent_autonomy: coord.projection().parent_autonomy,
            is_read_only_client: false,
            auth_revoked: false,
            connected: true,
        };
        let plan = coord.request_stop_child("child-a", &ctx).expect("stop a");
        assert_eq!(plan.control_id, "ctl-a");
        assert_eq!(plan.item_id, "a");
        assert_eq!(plan.session_id, "sess-1");
        assert_eq!(
            coord.request_stop_child("child-b", &ctx),
            Err(desk_protocol::SubagentStopDenial::ObservationOnly)
        );
        assert_eq!(coord.side_effect_count(), 1);
        coord.set_connected(false);
        assert_eq!(
            coord.request_stop_child("child-a", &ctx),
            Err(desk_protocol::SubagentStopDenial::Offline)
        );
        coord.set_connected(true);
        coord.reconcile_projection(build_subagent_projection(&snap));
        assert_eq!(
            coord.request_stop_child("child-a", &ctx),
            Err(desk_protocol::SubagentStopDenial::ObservationOnly)
        );
        assert_eq!(coord.projection().running_children_count(), 2);
        assert_eq!(coord.side_effect_count(), 1);
    }

    #[test]
    fn turn_diff_uses_only_the_assistant_items_own_saved_file_activity() {
        use serde_json::json;

        let record = |id: &str, turn: &str, evidence: Option<&str>| {
            let mut item =
                json!({"kind":"assistant_message","id":id,"text":"답변","status":"completed"});
            if let Some(path) = evidence {
                item["fileEvidence"] = json!({"files":[{"path":path,"action":"edit","state":"proposed"}],"truncated":false});
            }
            make_record(turn, 1, serde_json::from_value(item).unwrap())
        };
        let mut evidence_only = record("a", "first", Some("first.rs"));
        let Item::AssistantMessage(response) = &mut evidence_only.item else {
            panic!("missing response")
        };
        response.text.clear();
        let mut foreign = record("foreign", "first", Some("not-this-session"));
        foreign.session_id = "elsewhere".into();
        let mut wrong_thread = record("wrong-thread", "first", Some("not-this-thread"));
        wrong_thread.thread_id = "elsewhere".into();
        let failed = make_record("first", 2, serde_json::from_value(json!({
            "kind":"error","id":"failed","status":"failed","error":{"message":"exit 17"},
            "fileEvidence":{"files":[{"path":"applied.rs","action":"edit","state":"applied"}],"truncated":false}
        })).unwrap());
        let turns = ["first", "second"].map(|id| {
            serde_json::from_value(serde_json::json!({
                "id": id, "threadId":"thread-1", "sessionId":"sess-1", "status":"completed"
            }))
            .unwrap()
        });
        let items = build_thread_items(&SessionSnapshot {
            seq: 1,
            session: sample_session(),
            project_archived: false,
            threads: vec![],
            turns: turns.into(),
            items: vec![
                record("old", "first", None),
                evidence_only,
                record("b", "second", Some("second.rs")),
                record("orphan", "missing", Some("orphan.rs")),
                foreign,
                wrong_thread,
                failed,
            ],
            work_items: vec![],
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        });
        let responses: Vec<_> = items
            .iter()
            .filter(|item| item.role_kind == ThreadRoleKind::Assistant)
            .map(|item| {
                (
                    item.id.as_str(),
                    item.file_evidence
                        .as_ref()
                        .map(|e| e.files()[0].path.as_ref()),
                )
            })
            .collect();
        assert_eq!(
            responses,
            [
                ("old", None),
                ("a", Some("first.rs")),
                ("b", Some("second.rs")),
                ("orphan", None)
            ]
        );
        let failure = items.iter().find(|i| i.id == "failed").unwrap();
        assert_eq!(failure.role_kind, ThreadRoleKind::Error);
        assert_eq!(failure.body, "exit 17");
        assert_eq!(
            failure.file_evidence.as_ref().unwrap().files()[0]
                .path
                .as_ref(),
            "applied.rs"
        );
    }

    #[test]
    fn allows_only_loopback_http_urls_for_browser() {
        assert!(is_allowed_local_browser_url("http://127.0.0.1:4317"));
        assert!(is_allowed_local_browser_url("http://127.0.0.1:4317/bots"));
        assert!(is_allowed_local_browser_url(
            "http://localhost:4317/bots?tab=runs"
        ));
        assert!(is_allowed_local_browser_url(
            "http://af0123456789abcdef0123456789abcdef.localhost:4317/?token=tok"
        ));
        assert!(is_allowed_local_browser_url(
            "http://step0-host.localhost:4317/bots#panel"
        ));
        assert!(is_allowed_local_browser_url("http://AF1234.LOCALHOST:4317"));

        assert!(!is_allowed_local_browser_url("https://127.0.0.1:4317"));
        assert!(!is_allowed_local_browser_url(
            "https://af1234.localhost:4317"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost:0/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost:65536/bots"
        ));
        assert!(!is_allowed_local_browser_url("http://.localhost:4317"));
        assert!(!is_allowed_local_browser_url("http://-bad.localhost:4317"));
        assert!(!is_allowed_local_browser_url("http://bad-.localhost:4317"));
        assert!(!is_allowed_local_browser_url("http://a.b.localhost:4317"));
        assert!(!is_allowed_local_browser_url(
            "http://127.0.0.1.localhost:4317"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost.:4317"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://localhost:4317@evil.com/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost:4317@evil.com/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://user:pass@af1234.localhost:4317/bots"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://af1234.localhost:4317\\@evil.com"
        ));
        assert!(!is_allowed_local_browser_url(
            "http://localhost.evil.com:4317/bots"
        ));
        assert!(!is_allowed_local_browser_url("http://127.0.0.2:4317/bots"));
        assert!(!is_allowed_local_browser_url(
            "http://example.com:4317/bots"
        ));
        assert!(!is_allowed_local_browser_url("file:///etc/passwd"));
        assert!(!is_allowed_local_browser_url("http://127.0.0.1:0/bots"));
        assert!(!is_allowed_local_browser_url(
            "http://127.0.0.1:4317/bots\nfoo"
        ));
        assert!(open_in_browser("https://example.com").is_err());
        assert!(open_in_browser("https://af1234.localhost:4317").is_err());
        assert!(open_in_browser("http://af1234.localhost:4317@evil.com").is_err());
        assert!(open_in_browser("http://127.0.0.1.localhost:4317").is_err());
    }

    #[test]
    fn formats_standalone_and_auto_server_labels() {
        let home = std::path::Path::new("/tmp/agentflow-desk");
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
    fn thread_dates_use_message_local_day_across_turns_and_years() {
        use chrono::{TimeZone, Utc};

        let timestamp = |year, month, day, hour, minute| {
            Local
                .with_ymd_and_hms(year, month, day, hour, minute, 0)
                .single()
                .unwrap()
                .with_timezone(&Utc)
                .to_rfc3339()
        };
        let start = timestamp(2025, 7, 1, 23, 57);
        let midnight = timestamp(2025, 7, 2, 0, 2);
        let mut snap = SessionSnapshot {
            seq: 1,
            session: sample_session(),
            project_archived: false,
            threads: vec![],
            turns: vec![],
            items: vec![],
            work_items: vec![],
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };
        for (ix, (turn, body, at)) in [
            ("first", "", start.clone()),
            ("first", "a", start.clone()),
            ("second", "b", start.clone()),
            ("second", "invalid", "2025-02-30T22:15:00Z".into()),
            ("second", "missing date", "10:25".into()),
            ("second", "c", midnight),
            ("second", "d", timestamp(2025, 12, 31, 23, 59)),
            ("second", "e", timestamp(2026, 1, 1, 0, 1)),
            ("second", "f", timestamp(2026, 7, 1, 23, 57)),
        ]
        .into_iter()
        .enumerate()
        {
            let mut record = make_record(
                turn,
                ix as u64,
                Item::UserMessage(UserMessageFields {
                    id: format!("u-{ix}"),
                    status: ItemStatus::Completed,
                    input: TranscriptUserInput {
                        text: body.into(),
                        attachments: vec![],
                        from: None,
                        origin: None,
                    },
                    side_chat_delivery: None,
                }),
            );
            record.created_at = at;
            snap.items.push(record);
        }
        for id in ["first", "second"] {
            snap.turns.push(Turn {
                id: id.into(),
                thread_id: "thread-1".into(),
                session_id: "sess-1".into(),
                status: TurnStatus::Completed,
                started_at: start.clone(),
                row_id: None,
                completed_at: None,
                error: None,
                fork_point: None,
                kind: None,
            });
        }
        let items = build_thread_items(&snap);
        assert_eq!(
            items
                .iter()
                .map(|item| item.meta.as_deref())
                .collect::<Vec<_>>(),
            [
                Some("7/1 23:57"),
                Some("23:57"),
                None,
                None,
                Some("7/2 00:02"),
                Some("12/31 23:59"),
                Some("1/1 00:01"),
                Some("7/1 23:57")
            ]
        );
    }

    #[test]
    fn thread_dates_accept_minute_precision_with_a_valid_date_and_zone() {
        let canonical = "2026-11-29T04:39:00Z";
        let first = thread_timestamp(canonical, Some(&mut HashSet::new())).unwrap();
        let clock = thread_timestamp(canonical, None).unwrap();
        for equivalent in [
            "2026-11-29t04:39z",
            "2026-11-29 13:39+09",
            "2026-11-29T13:39+0900",
            "2026-11-28T23:39-05:00",
        ] {
            let mut days = HashSet::new();
            assert_eq!(
                thread_timestamp(equivalent, Some(&mut days)).as_ref(),
                Some(&first)
            );
            assert_eq!(
                thread_timestamp(canonical, Some(&mut days)).as_ref(),
                Some(&clock)
            );
        }
        for invalid in [
            "2026-02-30T04:39Z",
            "2026-11-29T24:39Z",
            "2026-11-29T04:60Z",
            "2026-11-29T04:39+09:60",
            "2026-11-29T04:39+é:x",
            "2026-11-29T04:39",
            "04:39Z",
        ] {
            assert!(thread_timestamp(invalid, None).is_none(), "{invalid}");
        }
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
            project_archived: false,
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
                            origin: None,
                        },
                        side_chat_delivery: None,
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
                    Item::AssistantMessage(AssistantMessageFields {
                        id: "a-1".to_string(),
                        status: ItemStatus::Completed,
                        text: "테스트 통과했습니다.".to_string(),
                        file_evidence: None,
                        genui_blocks: Vec::new(),
                    }),
                ),
            ],
            work_items: Vec::new(),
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

        assert_eq!(
            items
                .iter()
                .map(|item| item.role_kind.clone())
                .collect::<Vec<_>>(),
            [
                ThreadRoleKind::HookSummary,
                ThreadRoleKind::User,
                ThreadRoleKind::Tool,
                ThreadRoleKind::Assistant,
            ]
        );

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
        assert!(
            matches!(first, BackendMsg::ConnectionSnapshotUpdated(1, state) if state.last_seq == 7)
        );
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

        start_realtime_with_policy(client_401, rt_slot.clone(), rt_gen.clone(), 1, tx, policy)
            .await;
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
        let err_msg = rx2
            .recv()
            .await
            .expect("StateError after exhausted retries");
        assert!(matches!(err_msg, BackendMsg::StateError(_)));
        assert_eq!(calls_503.load(Ordering::SeqCst), 3);
        task_503.abort();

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
        assert_eq!(
            classify_approval_request_badge(&pending_val, false),
            "승인 요청"
        );
        assert_eq!(
            classify_approval_request_badge(&pending_val, true),
            "승인 종료"
        );

        let approved_val = serde_json::json!({
            "kind": "approval_request",
            "status": "completed",
            "decision": "allow_once",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(
            classify_approval_request_badge(&approved_val, true),
            "승인됨"
        );

        let denied_val = serde_json::json!({
            "kind": "approval_request",
            "status": "declined",
            "decision": "deny",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(
            classify_approval_request_badge(&denied_val, false),
            "거절됨"
        );

        let cancelled_val = serde_json::json!({
            "kind": "approval_request",
            "status": "cancelled",
            "title": "Run `ls -la ~/.claude/skills`"
        });
        assert_eq!(
            classify_approval_request_badge(&cancelled_val, true),
            "취소됨"
        );
    }

    #[test]
    fn formats_session_archive_errors_in_plain_korean_without_jargon() {
        let running_err = DeskError::HttpStatus {
            status: 409,
            message:
                r#"{"error":{"code":"af_run_not_ended","message":"Cannot archive af session"}}"#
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
    }

    #[test]
    fn formats_bot_channel_binding_403_owner_only_error_in_plain_korean() {
        let forbidden = DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"subscription_owner_only_required","message":"Subscription login bots require ownerOnlyChat=true"}}"#
                .to_string(),
        };
        let msg = format_bot_channel_binding_error_ko(&forbidden);
        assert!(msg.contains("구독 로그인 봇"));
        assert!(msg.contains("소유자 전용 대화"));
        assert!(!msg.contains("subscription_owner_only_required"));
        assert!(!msg.contains("ownerOnlyChat"));

        let direct = DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"direct_api_owner_only_chat_required","message":"Direct API bots require ownerOnlyChat=true"}}"#
                .to_string(),
        };
        let msg = format_bot_channel_binding_error_ko(&direct);
        assert!(msg.contains("직접 API 봇"));
        assert!(msg.contains("소유자 전용 대화"));
        assert!(!msg.contains("direct_api_owner_only_chat_required"));
        assert!(!msg.contains("ownerOnlyChat"));

        let estop = DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"estop_active"}}"#.to_string(),
        };
        assert!(format_bot_channel_binding_error_ko(&estop).contains("전체 정지"));

        let boot_hold = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"host_boot_hold"}}"#.to_string(),
        };
        assert!(format_bot_channel_binding_error_ko(&boot_hold).contains("재개 대기"));

        let generic = DeskError::HttpStatus {
            status: 500,
            message: "internal".to_string(),
        };
        assert_eq!(
            format_bot_channel_binding_error_ko(&generic),
            "채널 연결을 저장하지 못했습니다 (HTTP 500)."
        );

        assert!(format_bot_channel_binding_error_ko(&DeskError::SessionRevoked).contains("만료"));
    }

    #[test]
    fn formats_vault_and_sanitized_connector_refusals_without_raw_errors() {
        let vault = DeskError::HttpStatus {
            status: 500,
            message: r#"{"error":{"code":"vault_write_failed","message":"secret-path /tmp/key"}}"#
                .to_string(),
        };
        let vault_msg = format_bot_channel_binding_error_ko(&vault);
        assert!(vault_msg.contains("열쇠 보관함"));
        assert!(!vault_msg.contains("secret-path"));

        let protected = DeskError::HttpStatus {
            status: 503,
            message: r#"{"error":{"code":"protected_storage_unavailable","message":"locked"}}"#
                .to_string(),
        };
        let protected_msg =
            format_refusal_or_fallback(&protected, "OAuth 인증을 시작하지 못했습니다");
        assert!(protected_msg.contains("열쇠 보관함"));

        let echoed_secret = DeskError::HttpStatus {
            status: 422,
            message: r#"{"error":{"code":"invalid_secrets","message":"bad signingSecret: synthetic-value"}}"#
                .to_string(),
        };
        for shown in [
            format_bot_channel_binding_error_ko(&echoed_secret),
            format_refusal_or_fallback(&echoed_secret, "OAuth 연결을 완료하지 못했습니다"),
        ] {
            assert_eq!(shown, "입력한 인증 정보를 확인하고 다시 시도해 주세요.");
            assert!(!shown.contains("synthetic-value"));
            assert!(!shown.contains("signingSecret"));
        }

        let unknown_with_secret = DeskError::HttpStatus {
            status: 400,
            message: r#"{"error":{"code":"future_connector_code","message":"signingSecret: synthetic-value"}}"#
                .to_string(),
        };
        assert_eq!(
            format_bot_channel_binding_error_ko(&unknown_with_secret),
            "채널 연결을 저장하지 못했습니다 (HTTP 400)."
        );
        assert_eq!(
            format_refusal_or_fallback(&unknown_with_secret, "연결 목록을 불러오지 못했습니다"),
            "연결 목록을 불러오지 못했습니다 (HTTP 400)."
        );

        for (code, expected) in [
            (
                "oauth_state_expired",
                "인증 시간이 만료됐거나 상태가 일치하지 않으니 처음부터 다시 연결해 주세요.",
            ),
            (
                "oauth_client_not_configured",
                "OAuth 클라이언트 설정이 없어 연결을 시작할 수 없습니다.",
            ),
            (
                "oauth_token_exchange_failed",
                "OAuth 토큰 교환에 실패했습니다. 다시 시도해 주세요.",
            ),
            ("invalid_redirect_url", "허용되지 않은 리디렉션 주소입니다."),
            (
                "connector_credentials_missing",
                "연결 인증 정보가 없어 동기화할 수 없습니다.",
            ),
            (
                "intent_mismatch_or_expired",
                "설치 확인 요청이 만료됐거나 일치하지 않습니다. 다시 시도해 주세요.",
            ),
        ] {
            let err = DeskError::HttpStatus {
                status: 400,
                message: format!(
                    r#"{{"error":{{"code":"{code}","message":"signingSecret: synthetic-value"}}}}"#
                ),
            };
            let shown = format_refusal_or_fallback(&err, "작업을 처리하지 못했습니다");
            assert_eq!(shown, expected);
            assert!(!shown.contains("synthetic-value"));
        }

        for raw in ["not json secret-token", "<html><script>alert(1)</script>"] {
            let err = DeskError::HttpStatus {
                status: 500,
                message: raw.to_string(),
            };
            assert_eq!(
                format_refusal_or_fallback(&err, "MCP 도구를 설치하지 못했습니다"),
                "MCP 도구를 설치하지 못했습니다 (HTTP 500)."
            );
            assert_eq!(
                format_bot_channel_binding_error_ko(&err),
                "채널 연결을 저장하지 못했습니다 (HTTP 500)."
            );
        }
    }

    #[tokio::test]
    async fn execute_add_project_never_auto_creates_singleton_pm_session() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut recorded_requests = Vec::new();
            let snapshot_body = serde_json::json!({
                "seq": 1,
                "serverVersion": "0.7.7",
                "generatedAt": "2026-11-29T00:00:00Z",
                "settings": {},
                "projects": [{
                    "id": "proj-new",
                    "name": "new-repo",
                    "path": "/tmp/new-repo",
                    "createdAt": "2026-11-29T00:00:00Z"
                }],
                "sessions": [],
                "inbox": [],
                "automations": [],
                "scheduled": [],
                "runner": { "state": "connected", "providers": [] },
                "runners": []
            })
            .to_string();
            let responses = [
                (
                    "POST /api/af/project-add HTTP/1.1",
                    serde_json::json!({
                        "code": 0,
                        "stdout": serde_json::json!({
                            "project": { "id": "proj-new" }
                        }).to_string(),
                        "stderr": "",
                        "timedOut": false
                    })
                    .to_string(),
                ),
                ("GET /api/snapshot HTTP/1.1", snapshot_body),
            ];
            for (expected_head, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or_default().to_string();
                assert_eq!(first_line, expected_head);
                recorded_requests.push(first_line);
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
            recorded_requests
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
                .unwrap();
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = AtomicU64::new(7);
        let (tx, rx) = async_channel::unbounded();

        let outcome = execute_add_project(
            &client,
            &rt_slot,
            &tx,
            Some((&rt_gen, 7)),
            AddProjectSource::LocalFolder("/tmp/new-repo".to_string()),
        )
        .await
        .expect("add_project should succeed");
        assert_eq!(outcome.id.as_deref(), Some("proj-new"));
        assert_eq!(outcome.created_path, None);

        let recorded = server.await.unwrap();
        assert_eq!(
            recorded,
            vec![
                "POST /api/af/project-add HTTP/1.1",
                "GET /api/snapshot HTTP/1.1"
            ]
        );
        assert!(recorded.iter().all(|req| !req.contains("/pm/ensure")));

        match rx.try_recv().unwrap() {
            BackendMsg::ConnectionSnapshotUpdated(7, state) => {
                let snap = state.snapshot.expect("snapshot emitted");
                assert_eq!(snap.projects.len(), 1);
                assert!(snap.sessions.is_empty());
            }
            other => panic!(
                "unexpected backend message: {:?}",
                std::mem::discriminant(&other)
            ),
        }
    }

    #[tokio::test]
    async fn execute_add_empty_project_recovers_on_project_folder_exists() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let conflict = serde_json::json!({
                "error": {
                    "code": "project_folder_exists",
                    "message": "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: /Users/dev/AgentFlow/우리 동네 지도"
                }
            })
            .to_string();
            let snapshot_with_match = serde_json::json!({
                "seq": 2,
                "serverVersion": "0.7.7",
                "generatedAt": "2026-11-29T00:00:00Z",
                "settings": {},
                "projects": [{
                    "id": "proj-map",
                    "name": "우리 동네 지도",
                    "path": "/Users/dev/AgentFlow/우리 동네 지도",
                    "createdAt": "2026-11-29T00:00:00Z"
                }],
                "sessions": [],
                "inbox": [],
                "automations": [],
                "scheduled": [],
                "runner": { "state": "connected", "providers": [] },
                "runners": []
            })
            .to_string();
            let snapshot_without_match = serde_json::json!({
                "seq": 3,
                "serverVersion": "0.7.7",
                "generatedAt": "2026-11-29T00:00:00Z",
                "settings": {},
                "projects": [],
                "sessions": [],
                "inbox": [],
                "automations": [],
                "scheduled": [],
                "runner": { "state": "connected", "providers": [] },
                "runners": []
            })
            .to_string();
            for (head, status_line, body) in [
                (
                    "POST /api/projects/empty HTTP/1.1",
                    "409 Conflict",
                    conflict.clone(),
                ),
                ("GET /api/snapshot HTTP/1.1", "200 OK", snapshot_with_match),
                (
                    "POST /api/projects/empty HTTP/1.1",
                    "409 Conflict",
                    conflict,
                ),
                (
                    "GET /api/snapshot HTTP/1.1",
                    "200 OK",
                    snapshot_without_match,
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or_default().to_string();
                assert_eq!(first_line, head);
                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
                .unwrap();
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = AtomicU64::new(7);
        let (tx, rx) = async_channel::unbounded();

        let existing = execute_add_project(
            &client,
            &rt_slot,
            &tx,
            Some((&rt_gen, 7)),
            AddProjectSource::EmptyProject {
                name: "우리 동네 지도".to_string(),
                parent_dir: None,
                project_mode: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            existing.summary_ko,
            "이 이름의 프로젝트가 이미 목록에 있어요."
        );
        assert!(
            existing
                .guidance_ko
                .as_deref()
                .is_some_and(|g| g.contains("같은 이름의 폴더가 이미 있어요.")
                    && g.contains("/Users/dev/AgentFlow/우리 동네 지도"))
        );
        assert!(matches!(
            rx.try_recv().unwrap(),
            BackendMsg::ConnectionSnapshotUpdated(7, _)
        ));

        let unregistered = execute_add_project(
            &client,
            &rt_slot,
            &tx,
            Some((&rt_gen, 7)),
            AddProjectSource::EmptyProject {
                name: "우리 동네 지도".to_string(),
                parent_dir: None,
                project_mode: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(unregistered.summary_ko, "같은 이름의 폴더가 이미 있어요.");
        assert!(
            unregistered
                .guidance_ko
                .as_deref()
                .is_some_and(|g| g.contains("같은 이름의 폴더가 이미 있어요.")
                    && g.contains("목록에는 아직 없어요"))
        );
        assert!(matches!(
            rx.try_recv().unwrap(),
            BackendMsg::ConnectionSnapshotUpdated(7, _)
        ));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn fetch_and_emit_snapshot_drops_stale_scope_when_realtime_slot_empty() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let body = serde_json::json!({
                "seq": 9,
                "serverVersion": "0.7.7",
                "generatedAt": "2026-11-29T00:00:00Z",
                "settings": {},
                "projects": [{
                    "id": "proj-stale",
                    "name": "이전 연결",
                    "path": "/Users/dev/AgentFlow/이전 연결",
                    "createdAt": "2026-11-29T00:00:00Z"
                }],
                "sessions": [],
                "inbox": [],
                "automations": [],
                "scheduled": [],
                "runner": { "state": "connected", "providers": [] },
                "runners": []
            })
            .to_string();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await.unwrap();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
                .unwrap();
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = AtomicU64::new(2);
        let (tx, rx) = async_channel::unbounded();

        let dropped =
            fetch_and_emit_snapshot(&client, &rt_slot, &tx, Some((&rt_gen, 1)), true).await;
        assert!(dropped.is_none());
        assert!(rx.try_recv().is_err());

        let kept = fetch_and_emit_snapshot(&client, &rt_slot, &tx, Some((&rt_gen, 2)), true)
            .await
            .expect("matching generation returns projects");
        assert_eq!(kept.len(), 1);
        assert!(matches!(
            rx.try_recv().unwrap(),
            BackendMsg::ConnectionSnapshotUpdated(2, _)
        ));

        server.await.unwrap();
    }

    #[test]
    fn find_existing_empty_project_requires_exact_hint_and_excludes_archived() {
        let make_project =
            |id: &str, path: &str, archived_at: Option<&str>| desk_protocol::Project {
                code_scope_globs: Vec::new(),
                project_mode: None,
                id: id.to_string(),
                name: "지도".to_string(),
                slug: String::new(),
                path: path.to_string(),
                is_git_repo: true,
                default_branch: None,
                default_provider: None,
                default_model: None,
                default_effort: None,
                default_accounts: Default::default(),
                autonomy: None,
                autonomy_mode: String::new(),
                factory_limits: None,
                pinned: false,
                sort_order: 0,
                kind: String::new(),
                github: None,
                created_at: String::new(),
                updated_at: String::new(),
                archived_at: archived_at.map(str::to_string),
                kill_switch: false,
            };
        let hint_raw = serde_json::json!({
            "error": {
                "code": "project_folder_exists",
                "message": "같은 이름의 폴더가 이미 있어요: /Users/dev/AgentFlow/지도"
            }
        })
        .to_string();

        let other_suffix = vec![make_project("p-other", "/other/root/AgentFlow/지도", None)];
        assert!(find_existing_empty_project(&other_suffix, Some(&hint_raw)).is_none());
        assert!(find_existing_empty_project(&other_suffix, None).is_none());

        let archived_exact = vec![make_project(
            "p-arch",
            "/Users/dev/AgentFlow/지도",
            Some("2026-12-01T00:00:00Z"),
        )];
        assert!(find_existing_empty_project(&archived_exact, Some(&hint_raw)).is_none());
        assert!(find_existing_empty_project(&archived_exact, None).is_none());

        let mixed = vec![
            make_project(
                "p-arch",
                "/Users/dev/AgentFlow/지도",
                Some("2026-12-01T00:00:00Z"),
            ),
            make_project("p-live", "/Users/dev/AgentFlow/지도", None),
        ];
        assert_eq!(
            find_existing_empty_project(&mixed, Some(&hint_raw)).map(|p| p.id.as_str()),
            Some("p-live")
        );
        assert!(find_existing_empty_project(&mixed, None).is_none());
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

        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-token").unwrap())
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

    #[test]
    fn format_iso_hhmm_with_offset_handles_timezones_and_midnight_rollover() {
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29T04:39:10.123456+00:00", 540).as_deref(),
            Some("13:39")
        );
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29T23:30:00Z", 540).as_deref(),
            Some("08:30")
        );
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29T01:30:00Z", -300).as_deref(),
            Some("20:30")
        );
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29 13:39:10+09:00", 0).as_deref(),
            Some("04:39")
        );
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29t04:39z", 540).as_deref(),
            Some("13:39")
        );
        assert_eq!(
            format_iso_hhmm_with_offset("04:39", 540).as_deref(),
            Some("04:39")
        );
        assert_eq!(format_iso_hhmm_with_offset("invalid", 540), None);
        assert_eq!(
            format_iso_hhmm_with_offset("2026-11-29T04:39:10+99:00", 540),
            None
        );
        assert_eq!(parse_utc_offset_minutes("+0900\n"), Some(540));
        assert_eq!(parse_utc_offset_minutes("-0500"), Some(-300));
        assert_eq!(parse_utc_offset_minutes("Z"), Some(0));
    }

    #[test]
    fn maps_room_realtime_notices_to_backend_messages() {
        let msg_notice = RealtimeNotice::RoomMessage {
            room_id: "r-1".to_string(),
            chain_id: Some("c-1".to_string()),
            state: Some("TURN_ACTIVE".to_string()),
            turn_seq: Some(2),
            message: Some(Box::new(RoomMessage {
                message_id: "m-1".to_string(),
                room_id: "r-1".to_string(),
                sender_bot_id: Some("bot-a".to_string()),
                sender_role: "assistant".to_string(),
                content: "응답".to_string(),
                ..Default::default()
            })),
        };
        assert!(matches!(
            map_realtime_notice_to_backend_msg(msg_notice, 3),
            Some(BackendMsg::RoomMessageEvent { room_id, turn_seq: Some(2), message: Some(_), .. })
                if room_id == "r-1"
        ));

        let upd_notice = RealtimeNotice::RoomUpdated {
            room_id: "r-1".to_string(),
            event_type: "room.completed".to_string(),
            name: None,
            mode: None,
            state: Some("COMPLETED".to_string()),
            turn_owner: None,
            turn_seq: Some(3),
            hop_count: Some(2),
            max_hops: Some(6),
            active_chain_id: Some("c-1".to_string()),
            halt_reason: None,
            members: None,
        };
        assert!(matches!(
            map_realtime_notice_to_backend_msg(upd_notice, 3),
            Some(BackendMsg::RoomUpdatedEvent { room_id, state: Some(s), .. })
                if room_id == "r-1" && s == "COMPLETED"
        ));

        let prog_notice = RealtimeNotice::RoomProgress(RoomProgressEvent {
            room_id: "r-1".to_string(),
            chain_id: Some("c-1".to_string()),
            bot_id: "bot-a".to_string(),
            display_name: Some("구현봇".to_string()),
            provider: Some("codex".to_string()),
            model: Some("gpt-5.4".to_string()),
            hop: Some(1),
            max_hops: Some(6),
            phase: "running".to_string(),
            label: "응답 생성 중…".to_string(),
            heartbeat: true,
            has_output: false,
        });
        assert!(matches!(
            map_realtime_notice_to_backend_msg(prog_notice, 3),
            Some(BackendMsg::RoomProgressEvent(ev)) if ev.room_id == "r-1" && ev.bot_id == "bot-a"
        ));
        assert!(matches!(
            map_realtime_notice_to_backend_msg(RealtimeNotice::ConnectionBound, 3),
            Some(BackendMsg::RealtimeConnectionBound)
        ));
        assert!(matches!(
            map_realtime_notice_to_backend_msg(
                RealtimeNotice::Resynced {
                    reason: desk_protocol::types::ResyncReason::Gap,
                    seq: 12,
                },
                3
            ),
            Some(BackendMsg::RealtimeGapResynced)
        ));
    }

    #[test]
    fn bot_page_updated_notice_is_scoped_to_its_connection() {
        let notice = || RealtimeNotice::BotPageUpdated {
            bot_id: "bot-1".to_string(),
            page_id: "page-1".to_string(),
            revoked: true,
        };
        let mapped = map_realtime_notice_to_backend_msg(notice(), 7).expect("mapped notice");
        assert!(matches!(
            &mapped,
            BackendMsg::Scoped { connection: 7, msg }
                if matches!(
                    msg.as_ref(),
                    BackendMsg::BotPageChanged { bot_id, page_id, revoked: true }
                        if bot_id == "bot-1" && page_id == "page-1"
                )
        ));
        assert!(mapped.for_connection(8).is_none());
        let same = map_realtime_notice_to_backend_msg(notice(), 7).expect("mapped notice");
        assert!(matches!(
            same.for_connection(7),
            Some(BackendMsg::BotPageChanged {
                bot_id,
                page_id,
                revoked: true,
            }) if bot_id == "bot-1" && page_id == "page-1"
        ));
    }

    #[test]
    fn bot_memory_updated_notice_is_scoped_to_connection_epoch() {
        let notice = || RealtimeNotice::BotMemoryUpdated {
            bot_id: "bot-2".to_string(),
            event_type: "bot.memory.changed".to_string(),
        };
        let mapped = map_realtime_notice_to_backend_msg(notice(), 7).expect("mapped notice");
        assert!(matches!(
            &mapped,
            BackendMsg::Scoped { connection: 7, msg }
                if matches!(
                    msg.as_ref(),
                    BackendMsg::BotMemoryChanged { bot_id } if bot_id == "bot-2"
                )
        ));
        assert!(mapped.for_connection(8).is_none());
        let same = map_realtime_notice_to_backend_msg(notice(), 7).expect("mapped notice");
        assert!(matches!(
            same.for_connection(7),
            Some(BackendMsg::BotMemoryChanged { bot_id }) if bot_id == "bot-2"
        ));
    }

    #[test]
    fn session_tool_approval_queue_and_transcript_notices_are_connection_scoped() {
        for notice in [
            RealtimeNotice::SessionTranscriptChanged {
                session_id: "s-1".to_string(),
            },
            RealtimeNotice::SessionToolApprovalUpdated {
                session_id: "s-1".to_string(),
                approval_id: None,
                event_type: "session.tool_approval.created".to_string(),
            },
            RealtimeNotice::SessionSecretRequestUpdated {
                session_id: "s-1".to_string(),
                request_id: None,
                status: desk_protocol::SecretRequestStatus::Pending,
            },
            RealtimeNotice::SessionQueueUpdated {
                session_id: "s-1".to_string(),
                message_id: None,
                event_type: "session.queue.added".to_string(),
                reason: None,
            },
        ] {
            let mapped = map_realtime_notice_to_backend_msg(notice, 9).expect("mapped notice");
            assert!(mapped.for_connection(10).is_none());
        }
        assert!(BackendMsg::SessionTranscriptChanged("s-1".to_string()).is_connection_scoped());
        assert!(
            BackendMsg::SessionToolApprovalChanged {
                session_id: "s-1".to_string(),
            }
            .is_connection_scoped()
        );
        assert!(
            BackendMsg::SessionQueueChanged {
                session_id: "s-1".to_string(),
                reason: None,
            }
            .is_connection_scoped()
        );
    }

    #[test]
    fn room_members_refusal_maps_codes_and_masks_raw_http_errors() {
        let http = |status, message: &str| DeskError::HttpStatus {
            status,
            message: message.to_string(),
        };
        assert_eq!(
            room_members_refusal(&http(
                400,
                r#"{"error":{"code":"room_member_not_found","message":"missing"}}"#
            )),
            "고른 봇 가운데 없어진 봇이 있어요. 그 봇을 빼고 다시 저장해 주세요."
        );
        assert_eq!(
            room_members_refusal(&http(
                409,
                r#"{"error":{"code":"room_turn_active","message":"active"}}"#
            )),
            "지금 답하고 있는 봇은 뺄 수 없어요. 답이 끝난 뒤 다시 저장해 주세요."
        );
        assert_eq!(
            room_members_refusal(&http(
                409,
                r#"{"error":{"code":"turn_seq_conflict","message":"conflict"}}"#
            )),
            "다른 곳에서 그룹 대화가 먼저 바뀌었어요. 최신 상태를 확인한 뒤 다시 저장해 주세요."
        );
        assert_eq!(
            room_members_refusal(&http(500, "<html>secret stack trace</html>")),
            "그룹을 저장하지 못했어요. 잠시 후 다시 시도해 주세요."
        );
        let sanitized = room_members_refusal(&http(
            400,
            r#"{"error":{"code":"invalid_request","message":"그룹 이름이 너무 길어요"}}"#,
        ));
        assert_eq!(
            sanitized,
            "그룹을 저장하지 못했어요. 그룹 이름이 너무 길어요"
        );
    }

    #[test]
    fn auto_refetch_errors_mask_malformed_json_html_and_secrets() {
        let http = |status, message: &str| DeskError::HttpStatus {
            status,
            message: message.to_string(),
        };
        let secret = "sk-secret-token-value-12345";
        for err in [
            http(500, &format!("<html>trace {secret}</html>")),
            http(502, &format!("{{bad-json {secret}")),
            http(
                400,
                &format!(r#"{{"error":{{"code":"internal","message":"Bearer {secret}"}}}}"#),
            ),
            http(
                403,
                &format!(r#"{{"error":{{"code":"forbidden","message":"{secret}"}}}}"#),
            ),
        ] {
            let room_msg = safe_room_read_error(&err);
            let mem_msg = safe_bot_memory_load_error(&err);
            assert!(!room_msg.contains(secret), "{room_msg}");
            assert!(!mem_msg.contains(secret), "{mem_msg}");
            assert!(!room_msg.contains("<html"), "{room_msg}");
            assert!(!mem_msg.contains("<html"), "{mem_msg}");
        }
        assert_eq!(
            safe_room_read_error(&http(500, "{broken")),
            "그룹 정보를 불러오지 못했어요. 잠시 후 다시 시도해 주세요."
        );
        assert_eq!(
            safe_bot_memory_load_error(&http(500, "{broken")),
            "메모리를 불러오지 못했어요. 잠시 후 다시 시도해 주세요."
        );
        assert_eq!(
            safe_room_read_error(&DeskError::SessionRevoked),
            "세션이 만료되었습니다. 다시 연결해 주세요."
        );
        assert_eq!(
            safe_bot_memory_load_error(&http(403, "forbidden raw")),
            "메모리 접근 권한이 없습니다."
        );
    }

    #[test]
    fn personal_capability_changed_notice_maps_and_respects_connection_epoch() {
        let mapped =
            map_realtime_notice_to_backend_msg(RealtimeNotice::PersonalCapabilityChanged, 7);
        assert!(matches!(
            mapped,
            Some(BackendMsg::PersonalCapabilityChanged { connection: 7 })
        ));
        let msg = mapped.unwrap();
        assert!(!msg.is_from_previous_quota_connection(7));
        assert!(msg.is_from_previous_quota_connection(8));
    }

    #[test]
    fn factory_notices_map_scoped_and_drop_on_replaced_connection() {
        let changed = map_realtime_notice_to_backend_msg(
            RealtimeNotice::FactoryChanged {
                project_id: "alpha".to_string(),
            },
            7,
        )
        .expect("factory changed message");
        assert!(matches!(
            &changed,
            BackendMsg::Scoped { connection: 7, msg }
                if matches!(msg.as_ref(), BackendMsg::FactoryChanged(pid) if pid == "alpha")
        ));
        assert!(changed.for_connection(8).is_none());

        let stop = map_realtime_notice_to_backend_msg(RealtimeNotice::FactoryStopChanged, 7)
            .expect("factory stop changed message");
        assert!(matches!(
            &stop,
            BackendMsg::Scoped { connection: 7, msg }
                if matches!(msg.as_ref(), BackendMsg::FactoryStopChanged)
        ));
        assert!(stop.for_connection(8).is_none());
    }

    #[test]
    fn preset_bot_matching_by_display_name_is_idempotent_and_builds_valid_requests() {
        let existing = vec![
            BotSummary {
                bot_id: "bot-dd".to_string(),
                slug: "deep-drill".to_string(),
                display_name: "딥 드릴".to_string(),
                state: "active".to_string(),
                ..Default::default()
            },
            BotSummary {
                bot_id: "bot-ui-arch".to_string(),
                slug: "ui-design-bot".to_string(),
                display_name: "UI 디자인 봇".to_string(),
                state: "archived".to_string(),
                ..Default::default()
            },
            BotSummary {
                bot_id: "bot-ui-active".to_string(),
                slug: "ui-design-bot-2".to_string(),
                display_name: "UI 디자인 봇".to_string(),
                state: "active".to_string(),
                ..Default::default()
            },
        ];

        assert_eq!(
            match_preset_bot_summary_id(&existing, "딥 드릴").as_deref(),
            Some("bot-dd")
        );
        assert_eq!(
            match_preset_bot_summary_id(&existing, "딥드릴").as_deref(),
            Some("bot-dd")
        );
        assert_eq!(
            match_preset_bot_summary_id(&existing, "UI 디자인 봇").as_deref(),
            Some("bot-ui-active")
        );
        assert_eq!(
            match_preset_bot_summary_id(&existing, "레드팀 검증 봇"),
            None
        );

        let missing_spec = PresetBotSpec {
            slug_base: "redteam-verifier".to_string(),
            display_name: "레드팀 검증 봇".to_string(),
            agent_harness: "codex".to_string(),
            role: "리스크·반론 검증".to_string(),
            instructions_md: "칭찬 금지.".to_string(),
            execution_mode: "single_pass".to_string(),
            avatar_seed: "preset:2".to_string(),
        };
        let req = build_preset_bot_create_request(&missing_spec, &existing);
        assert_eq!(req.slug, "redteam-verifier");
        assert_eq!(req.display_name, "레드팀 검증 봇");
        assert_eq!(req.agent_harness.as_deref(), Some("codex"));
        assert_eq!(req.role, "리스크·반론 검증");
        assert_eq!(req.instructions_md.as_deref(), Some("칭찬 금지."));
    }

    #[test]
    fn cap_diff_file_and_screenshot_enforce_memory_bounds() {
        use desk_protocol::{DiffChange, DiffFile};

        let big_patch = "a\n".repeat(MAX_DIFF_PATCH_BYTES_PER_FILE);
        let file = DiffFile {
            path: "a.rs".to_string(),
            previous_path: None,
            change: DiffChange::Modify,
            additions: 1,
            deletions: 0,
            binary: false,
            patch: big_patch,
        };
        let diff = DiffResult {
            scope: DiffScope::Session,
            files: vec![file; MAX_DIFF_FILES_IN_MEMORY + 20],
            turns: Vec::new(),
            against: None,
        };
        let capped = cap_diff_result(diff);
        assert_eq!(capped.files.len(), MAX_DIFF_FILES_IN_MEMORY);
        assert!(capped.files[0].patch.len() <= MAX_DIFF_PATCH_BYTES_PER_FILE);
        assert!(capped.files[0].patch.ends_with('\n'));

        let oversized_file = SessionFileContentResponse {
            path: "big.txt".to_string(),
            content: "한".repeat(MAX_SESSION_FILE_PREVIEW_BYTES),
            size_bytes: 2_000_000,
            binary: false,
            truncated: false,
        };
        let capped_file = cap_session_file_content(oversized_file);
        assert!(capped_file.truncated);
        assert!(capped_file.content.len() <= MAX_SESSION_FILE_PREVIEW_BYTES);

        assert!(cap_screenshot_bytes(Vec::new()).is_none());
        assert!(cap_screenshot_bytes(vec![1u8; MAX_SCREENSHOT_BYTES + 1]).is_none());
        assert!(cap_screenshot_bytes(vec![1u8; 1024]).is_some());
    }

    #[test]
    fn workflow_progress_settings_reject_stale_connection_and_request() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(runtime, tx);
        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:12345", "t".repeat(32)).unwrap())
                .unwrap();
        let first = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let request = backend.factory_settings_gen.fetch_add(1, Ordering::AcqRel) + 1;
        assert!(backend.accepts_factory_settings(first, request));
        let second = install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        assert!(!backend.accepts_factory_settings(first, request));
        let next = backend.factory_settings_gen.fetch_add(1, Ordering::AcqRel) + 1;
        assert!(!backend.accepts_factory_settings(second, request));
        assert!(backend.accepts_factory_settings(second, next));
    }

    #[test]
    fn bot_patch_settings_tracks_per_bot_generation_and_in_flight_state() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(rt, tx);

        assert!(!backend.has_in_flight_bot_patch("bot-1"));
        let g1 = backend.patch_bot_settings("bot-1".to_string(), BotPatchRequest::default());
        let g2 = backend.patch_bot_settings("bot-1".to_string(), BotPatchRequest::default());
        let g_other = backend.patch_bot_settings("bot-2".to_string(), BotPatchRequest::default());
        assert_eq!(g1, 1);
        assert_eq!(g2, 2);
        assert_eq!(g_other, 1);
        assert!(backend.has_in_flight_bot_patch("bot-1"));
        assert!(backend.has_in_flight_bot_patch("bot-2"));

        assert!(!backend.mark_bot_patch_handled("bot-1", g1));
        assert!(backend.has_in_flight_bot_patch("bot-1"));
        assert!(backend.mark_bot_patch_handled("bot-1", g2));
        assert!(!backend.has_in_flight_bot_patch("bot-1"));

        backend.clear_bot_patch_state("bot-2");
        assert!(!backend.has_in_flight_bot_patch("bot-2"));

        let connection = backend.connection_generation();
        let mut received_gens = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let Some(BackendMsg::BotSettingsPatched {
                bot_id, patch_gen, ..
            }) = msg.for_connection(connection)
            {
                received_gens.push((bot_id, patch_gen));
            }
        }
        assert_eq!(
            received_gens,
            vec![
                ("bot-1".to_string(), 1),
                ("bot-1".to_string(), 2),
                ("bot-2".to_string(), 1),
            ]
        );
    }

    #[test]
    fn bot_snapshot_guard_rejects_pre_patch_get_after_patch_completes() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(rt, tx);

        let t0 = Instant::now();
        assert!(backend.should_apply_bot_snapshot("bot-1", t0));

        std::thread::sleep(Duration::from_millis(2));
        let g1 = backend.patch_bot_settings("bot-1".to_string(), BotPatchRequest::default());
        assert!(!backend.should_apply_bot_snapshot("bot-1", t0));

        std::thread::sleep(Duration::from_millis(2));
        assert!(backend.mark_bot_patch_handled("bot-1", g1));
        assert!(!backend.has_in_flight_bot_patch("bot-1"));
        assert!(!backend.should_apply_bot_snapshot("bot-1", t0));

        std::thread::sleep(Duration::from_millis(2));
        let t2 = Instant::now();
        assert!(backend.should_apply_bot_snapshot("bot-1", t2));

        backend.clear_bot_patch_state("bot-1");
        assert!(backend.should_apply_bot_snapshot("bot-1", t0));
    }

    #[test]
    fn bot_model_patch_and_metadata_patch_guards_are_independent() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(rt, tx);

        let t0 = Instant::now();
        assert!(backend.should_apply_bot_model_snapshot("bot-1", t0));
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", t0));

        backend.begin_bot_model_patch_for_test("bot-1");
        assert!(!backend.should_apply_bot_model_snapshot("bot-1", t0));
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", t0));

        std::thread::sleep(Duration::from_millis(2));
        backend.finish_bot_model_patch_for_test("bot-1", true);
        assert!(!backend.has_in_flight_bot_model_patch("bot-1"));
        assert!(!backend.should_apply_bot_model_snapshot("bot-1", t0));
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", t0));

        std::thread::sleep(Duration::from_millis(2));
        let t_after_model = Instant::now();
        assert!(backend.should_apply_bot_model_snapshot("bot-1", t_after_model));

        let g_meta = backend.patch_bot_settings("bot-1".to_string(), BotPatchRequest::default());
        assert!(!backend.should_apply_bot_metadata_snapshot("bot-1", t_after_model));
        assert!(backend.should_apply_bot_model_snapshot("bot-1", t_after_model));

        std::thread::sleep(Duration::from_millis(2));
        assert!(backend.mark_bot_patch_handled("bot-1", g_meta));
        assert!(!backend.should_apply_bot_metadata_snapshot("bot-1", t_after_model));
        assert!(backend.should_apply_bot_model_snapshot("bot-1", t_after_model));

        std::thread::sleep(Duration::from_millis(2));
        let t_after_meta = Instant::now();
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", t_after_meta));

        backend.clear_bot_patch_state("bot-1");
        assert!(backend.should_apply_bot_model_snapshot("bot-1", t0));
        assert!(backend.should_apply_bot_metadata_snapshot("bot-1", t0));
    }

    #[test]
    fn sync_agent_config_to_cli_without_client_never_drops_on_full_bounded_channel() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::bounded(1);
        tx.try_send(BackendMsg::HeartbeatAck).expect("fill channel");
        let backend = BackendController::new(rt.clone(), tx);

        backend.sync_agent_config_to_cli(Some("proj-1".to_string()), None);

        let first = rt.block_on(rx.recv()).expect("first msg");
        assert!(matches!(first, BackendMsg::HeartbeatAck));
        let second = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(2), rx.recv()).await })
            .expect("second msg timeout")
            .expect("second msg");
        match second {
            BackendMsg::AgentConfigCliSynced { project_id, result } => {
                assert_eq!(project_id.as_deref(), Some("proj-1"));
                assert!(result.is_err());
            }
            _ => panic!("expected AgentConfigCliSynced"),
        }
    }

    #[test]
    fn self_improvement_project_and_export_reject_stale_connection_and_request() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, _rx) = async_channel::bounded(8);
        let backend = BackendController::new(rt, tx);

        let conn1 = backend.connection_generation();
        let p_req1 = backend
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let e_req1 = backend
            .self_improvement_export_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        assert!(backend.accepts_self_improvement_project(conn1, p_req1));
        assert!(backend.accepts_self_improvement_export(conn1, e_req1));

        let p_req2 = backend
            .self_improvement_project_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        let e_req2 = backend
            .self_improvement_export_gen
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        assert!(!backend.accepts_self_improvement_project(conn1, p_req1));
        assert!(backend.accepts_self_improvement_project(conn1, p_req2));
        assert!(!backend.accepts_self_improvement_export(conn1, e_req1));
        assert!(backend.accepts_self_improvement_export(conn1, e_req2));

        let conn2 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
        assert!(!backend.accepts_self_improvement_project(conn1, p_req2));
        assert!(backend.accepts_self_improvement_project(conn2, p_req2));
        assert!(!backend.accepts_self_improvement_export(conn1, e_req2));
        assert!(backend.accepts_self_improvement_export(conn2, e_req2));
    }

    #[test]
    fn refresh_self_improvement_proposals_sends_explicit_mode_and_emits_project_loaded() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::bounded(8);
        let backend = BackendController::new(rt.clone(), tx);

        let (addr, server) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.expect("read");
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(
                        "POST /api/projects/proj-1/self-improvement/refresh HTTP/1.1"
                    ),
                    "unexpected request: {req_text}"
                );
                let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: serde_json::Value =
                    serde_json::from_str(body_str).expect("parse request body");
                assert_eq!(body_json, serde_json::json!({ "mode": "auto" }));
                let resp_body = serde_json::json!({
                    "projectId": "proj-1",
                    "settings": {
                        "enabled": true,
                        "captureReviewLessons": true,
                        "proposalMode": "draft_only"
                    },
                    "g7PromotionBlocked": true,
                    "maxAllowedStage": "proposed",
                    "proposals": [],
                    "lessons": []
                })
                .to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream
                    .write_all(http_resp.as_bytes())
                    .await
                    .expect("write response");
            });
            (addr, server)
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").expect("cfg");
        let client = DeskClient::new(cfg).expect("client");
        *backend.client_slot.lock().expect("client slot") = Some(client);

        let conn = backend.connection_generation();
        backend.refresh_self_improvement_proposals(conn, "proj-1".to_string());

        let msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(2), rx.recv()).await })
            .expect("msg timeout")
            .expect("msg");
        match msg {
            BackendMsg::SelfImprovementProjectLoaded {
                connection,
                project_id,
                result,
                ..
            } => {
                assert_eq!(connection, conn);
                assert_eq!(project_id, "proj-1");
                let state = result.expect("loaded state");
                assert_eq!(state.project_id, "proj-1");
                assert!(state.settings.capture_review_lessons);
            }
            _ => panic!("expected SelfImprovementProjectLoaded"),
        }
        rt.block_on(server).expect("server join");
    }

    #[cfg(unix)]
    #[test]
    fn backend_refresh_self_improvement_proposals_real_server_journey_e2e() {
        use std::fs::{self, File};
        use std::io::{BufRead, BufReader};
        use std::os::unix::fs::PermissionsExt;
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, Stdio};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        struct ServerHandle {
            port: u16,
            child: Child,
            _guard: TempDirGuard,
        }
        impl Drop for ServerHandle {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        let server_bin = crate::test_server_bin::af_desk_server_bin();
        let migrations_dir = crate::test_server_bin::migrations_dir();

        let spawn_srv = |label: &str, af_bin: Option<&Path>| -> (PathBuf, ServerHandle) {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "af-desk-gpui-si-{label}-{}-{seq}-{nanos}",
                std::process::id()
            ));
            for sub in ["home", "xdg-state", "afdesk-home", "data", "lock"] {
                fs::create_dir_all(root.join(sub)).expect("create temp sub");
            }
            let guard = TempDirGuard(root.clone());

            fs::write(
                root.join("data/settings.json"),
                serde_json::to_string(&serde_json::json!({
                    "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
                    "selfImprovement": {
                        "enabled": true,
                        "captureReviewLessons": true,
                        "proposalMode": "draft_only"
                    }
                }))
                .expect("serialize settings"),
            )
            .expect("write settings");

            let token_file = root.join("install-token");
            fs::write(&token_file, format!("{TEST_TOKEN}\n")).expect("write token");
            fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600))
                .expect("chmod token");
            let stderr_file = File::create(root.join("server.stderr")).expect("create stderr");

            let path_env =
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/opt/homebrew/bin".into());
            let mut cmd = Command::new(&server_bin);
            cmd.env_clear()
                .env("PATH", path_env)
                .env("HOME", root.join("home"))
                .env("XDG_STATE_HOME", root.join("xdg-state"))
                .env("AFDESK_HOME", root.join("afdesk-home"))
                .env("AFDESK_TEST", "1")
                .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
                .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
                .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
                .env("NO_PROXY", "127.0.0.1,localhost,::1")
                .env("no_proxy", "127.0.0.1,localhost,::1")
                .args([
                    "--host",
                    "127.0.0.1",
                    "--port",
                    "0",
                    "--version",
                    "0.1.0-desk-gpui-si-e2e",
                ])
                .arg("--token-file")
                .arg(&token_file)
                .arg("--lock-home")
                .arg(root.join("lock"))
                .arg("--data-dir")
                .arg(root.join("data"))
                .arg("--migrations-dir")
                .arg(&migrations_dir)
                .arg("--instance-id")
                .arg(format!("desk-gpui-si-{seq}"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::from(stderr_file));

            for k in ["TMPDIR", "LANG", "LC_ALL"] {
                if let Ok(v) = std::env::var(k) {
                    cmd.env(k, v);
                }
            }
            if let Some(af) = af_bin {
                cmd.env("AF_BIN", af);
            }

            let mut child = cmd.spawn().expect("spawn af-desk-server");
            let stdout = child.stdout.take().expect("capture stdout");
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read ready line");
            assert!(n > 0, "af-desk-server exited before ready line");
            let ready: serde_json::Value = serde_json::from_str(line.trim()).expect("parse ready");
            let port = ready["port"].as_u64().expect("ready port") as u16;
            assert!(port > 0, "ready port must be positive");
            (
                root,
                ServerHandle {
                    port,
                    child,
                    _guard: guard,
                },
            )
        };

        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );

        let create_project = |port: u16, name: &str, path: &Path| -> String {
            let body = serde_json::json!({
                "name": name,
                "path": path.display().to_string()
            })
            .to_string();
            let req = format!(
                "POST /api/projects HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let raw_resp = rt.block_on(async {
                let mut stream = TcpStream::connect(("127.0.0.1", port))
                    .await
                    .expect("connect server");
                stream
                    .write_all(req.as_bytes())
                    .await
                    .expect("write create project");
                let mut buf = Vec::new();
                stream
                    .read_to_end(&mut buf)
                    .await
                    .expect("read create resp");
                String::from_utf8(buf).expect("utf8 resp")
            });
            let resp_body = raw_resp.split("\r\n\r\n").nth(1).expect("http body");
            let parsed: serde_json::Value = serde_json::from_str(resp_body).expect("project json");
            parsed["project"]["id"]
                .as_str()
                .expect("project id")
                .to_string()
        };

        let wait_healthy = |port: u16| {
            rt.block_on(async {
                for _ in 0..40 {
                    if DeskClient::probe_health(&format!("http://127.0.0.1:{port}"))
                        .await
                        .is_ok()
                    {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                panic!("server did not become healthy");
            });
        };

        let (no_af_root, no_af_srv) = spawn_srv("no-af", None);
        wait_healthy(no_af_srv.port);
        let no_af_repo = no_af_root.join("git-repo");
        fs::create_dir_all(no_af_repo.join(".agent-flow")).expect("create .agent-flow");
        let run_git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&no_af_repo)
                .args(args)
                .output()
                .expect("spawn git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.name", "Test"]);
        run_git(&["config", "user.email", "test@example.com"]);
        fs::write(
            no_af_repo.join(".agent-flow/arch-rules.toml"),
            "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-no-legacy-hack\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"LEGACY_HACK\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
        )
        .expect("write arch-rules.toml");
        fs::write(no_af_repo.join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").expect("write");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "feat: initial"]);
        fs::write(
            no_af_repo.join("lib.rs"),
            "pub fn bad() -> i32 { LEGACY_HACK }\n",
        )
        .expect("write");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "feat: add hack"]);
        fs::write(no_af_repo.join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").expect("write");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "fix: remove hack"]);

        let pid_local = create_project(no_af_srv.port, "GPUI Local Git", &no_af_repo);
        let (tx, rx) = async_channel::bounded(8);
        let backend = BackendController::new(rt.clone(), tx);
        let cfg = DeskConfig::new(format!("http://127.0.0.1:{}", no_af_srv.port), TEST_TOKEN)
            .expect("cfg");
        let client = DeskClient::new(cfg).expect("client");
        *backend.client_slot.lock().expect("client slot") = Some(client);

        let conn = backend.connection_generation();
        backend.refresh_self_improvement_proposals(conn, pid_local.clone());
        let local_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("local refresh timeout")
            .expect("local refresh msg");
        match local_msg {
            BackendMsg::SelfImprovementProjectLoaded {
                project_id,
                result: Ok(state),
                ..
            } => {
                assert_eq!(project_id, pid_local);
                assert!(!state.proposals.is_empty());
            }
            BackendMsg::SelfImprovementProjectLoaded {
                result: Err(err), ..
            } => panic!("expected Ok SelfImprovementProjectLoaded, got Err: {err}"),
            _ => panic!("expected SelfImprovementProjectLoaded"),
        }

        fs::write(
            no_af_repo.join(".agent-flow/arch-rules.toml"),
            "invalid = [toml",
        )
        .expect("write broken arch-rules.toml");
        backend.refresh_self_improvement_proposals(conn, pid_local.clone());
        let bad_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("bad toml timeout")
            .expect("bad toml msg");
        match bad_msg {
            BackendMsg::SelfImprovementProjectLoaded {
                project_id,
                result: Err(err_msg),
                ..
            } => {
                assert_eq!(project_id, pid_local);
                assert!(
                    err_msg.contains("arch_backtest_failed"),
                    "expected arch_backtest_failed in UI error, got {err_msg}"
                );
            }
            BackendMsg::SelfImprovementProjectLoaded { result: Ok(_), .. } => {
                panic!("expected Err SelfImprovementProjectLoaded, got Ok");
            }
            _ => panic!("expected SelfImprovementProjectLoaded"),
        }

        drop(no_af_srv);

        let af_seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let af_bin_root = std::env::temp_dir().join(format!(
            "af-desk-gpui-si-bin-{}-{af_seq}",
            std::process::id()
        ));
        fs::create_dir_all(&af_bin_root).expect("create af bin root");
        let _af_bin_guard = TempDirGuard(af_bin_root.clone());
        let retro_json_path = af_bin_root.join("retro.json");
        fs::write(
            &retro_json_path,
            serde_json::to_string(&serde_json::json!({
                "format": "af-retro/1",
                "read_only": true,
                "run": null,
                "runs_analyzed": 1,
                "outcomes": {
                    "done": 1, "aborted": 0, "active": 0,
                    "blocked_events": 0, "task_failures": 0, "provider_errors": 0
                },
                "verify": {
                    "total": 1, "green": 1, "failed": 0, "error": 0, "unavailable": 0,
                    "incomplete": 0, "invalid": 0, "flaky": 0, "contract_broken": 0,
                    "test_first": 0, "failing_gates": {}
                },
                "cost": {
                    "calls": 2, "usd": 0.1, "known_usd": 0.1, "usd_missing": 0,
                    "effort_drift_calls": 0, "effort_unknown_calls": 0, "model_drift_calls": 0
                },
                "review": {
                    "total": 2, "approve": 1, "request_changes": 1, "unavailable": 0,
                    "rework_renders": 1, "ungrounded_findings": 0,
                    "partial_or_failed_coverage": 0, "limit_reached": 0,
                    "max_request_changes_per_run": 1
                },
                "skills": {
                    "renders": 1, "budget_over_renders": 0, "truncated_renders": 0,
                    "total_render_bytes": 128, "total_skill_bytes": 64, "skipped_skill_events": 0,
                    "skill_reads": 1, "full_reads": 1, "partial_reads": 0,
                    "duplicate_reads": 0, "top_read_files": []
                },
                "runs": [
                    {
                        "run": "run-1", "composition": "default", "model_observed": "model-a",
                        "status": "done", "verify_total": 1, "verify_failed": 0, "verify_error": 0,
                        "verify_unavailable": 0, "verify_incomplete": 0, "verify_invalid": 0,
                        "verify_flaky": 0, "review_request_changes": 1, "rework_renders": 1,
                        "calls": 2, "known_usd": 0.1, "usd_missing": 0, "effort_drift_calls": 0,
                        "skill_reads": 1, "duplicate_skill_reads": 0, "budget_over_renders": 0
                    }
                ],
                "recommendations": [
                    {
                        "code": "review_contract_drift",
                        "severity": "high",
                        "category": "review",
                        "targetSurface": "skills",
                        "evidence": "Review drift with Bearer gpuiSecret1234567890",
                        "action": "Check contract before review"
                    }
                ]
            }))
            .expect("retro json"),
        )
        .expect("write retro fixture");
        let fake_af = af_bin_root.join("fake-af.sh");
        fs::write(
            &fake_af,
            format!(
                "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 2\n",
                retro_json_path.display()
            ),
        )
        .expect("write fake af");
        fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

        let (af_root, af_srv) = spawn_srv("with-af", Some(&fake_af));
        wait_healthy(af_srv.port);
        let af_repo = af_root.join("repo");
        fs::create_dir_all(&af_repo).expect("af repo");
        let pid_af = create_project(af_srv.port, "GPUI AF Retro", &af_repo);

        let cfg_af = DeskConfig::new(format!("http://127.0.0.1:{}", af_srv.port), TEST_TOKEN)
            .expect("cfg af");
        let client_af = DeskClient::new(cfg_af).expect("client af");
        *backend.client_slot.lock().expect("client slot") = Some(client_af);
        let conn_af = backend.connection_generation();
        backend.refresh_self_improvement_proposals(conn_af, pid_af.clone());
        let af_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("af refresh timeout")
            .expect("af refresh msg");
        match af_msg {
            BackendMsg::SelfImprovementProjectLoaded {
                project_id,
                result: Ok(state),
                ..
            } => {
                assert_eq!(project_id, pid_af);
                assert!(
                    state
                        .proposals
                        .iter()
                        .any(|p| p.lesson.contains("Check contract before review"))
                );
                assert!(
                    state
                        .lessons
                        .iter()
                        .any(|l| l.source_ref.as_deref() == Some("retro:review_contract_drift"))
                );
                assert!(
                    state
                        .lessons
                        .iter()
                        .all(|l| !l.text.contains("gpuiSecret1234567890"))
                );
            }
            BackendMsg::SelfImprovementProjectLoaded {
                result: Err(err), ..
            } => panic!("expected Ok SelfImprovementProjectLoaded, got Err: {err}"),
            _ => panic!("expected SelfImprovementProjectLoaded"),
        }
    }

    #[test]
    fn format_work_item_error_ko_maps_all_errors_to_korean_without_raw_english() {
        let cases = [
            (
                DeskError::SessionRevoked,
                "세션이 만료되었습니다",
            ),
            (
                DeskError::Transport("connection refused".to_string()),
                "서버와 통신하지 못했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 409,
                    message: r#"{"code":"session_archived"}"#.to_string(),
                },
                "보관된 대화에서는 작업 항목을 변경할 수 없습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 409,
                    message: r#"{"code":"work_item_revision_conflict"}"#.to_string(),
                },
                "다른 기기나 AI가 먼저 이 할 일을 바꿨어요",
            ),
            (
                DeskError::HttpStatus {
                    status: 403,
                    message: r#"{"code":"work_item_human_protected"}"#.to_string(),
                },
                "보호된 할 일이에요",
            ),
            (
                DeskError::HttpStatus {
                    status: 409,
                    message: r#"{"code":"work_item_unmet_dependencies"}"#.to_string(),
                },
                "먼저 끝내야 할 할 일이 남아 있어서",
            ),
            (
                DeskError::HttpStatus {
                    status: 409,
                    message: r#"{"code":"work_item_terminal_revival_blocked"}"#.to_string(),
                },
                "이미 끝났거나 제외된 할 일이에요",
            ),
            (
                DeskError::HttpStatus {
                    status: 409,
                    message: r#"{"code":"work_item_idempotency_conflict"}"#.to_string(),
                },
                "같은 요청 번호로 다른 내용을 보냈어요",
            ),
            (
                DeskError::HttpStatus {
                    status: 403,
                    message: r#"{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"#.to_string(),
                },
                "이 기기는 읽기 전용이라 할 일을 넣거나 바꿀 수 없어요",
            ),
            (
                DeskError::HttpStatus {
                    status: 404,
                    message: r#"{"code":"work_item_not_found"}"#.to_string(),
                },
                "작업 항목을 찾을 수 없습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"evidence_required_for_completion","message":"Transitioning a work item to verified_done requires a fresh, non-empty evidenceRef."}"#.to_string(),
                },
                "완료 근거가 필요합니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"invalid_work_item_evidence_too_long","message":"evidenceRef exceeds 1000 characters"}"#.to_string(),
                },
                "완료 근거가 허용 길이를 초과했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"work_item_limit_exceeded","message":"Session work item limit (200) exceeded"}"#.to_string(),
                },
                "작업 항목 수 상한을 초과했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"invalid_work_item_title_too_long","message":"title exceeds 400 characters"}"#.to_string(),
                },
                "작업 항목 입력 길이가 허용 범위를 초과했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"invalid_work_item_constraint_too_long","message":"verbatimConstraint exceeds 2000 characters"}"#.to_string(),
                },
                "작업 항목 입력 길이가 허용 범위를 초과했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"invalid_work_item_evidence_ref","message":"evidenceRef must be a string"}"#.to_string(),
                },
                "작업 항목을 변경하지 못했습니다 (HTTP 400)",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"error":{"code":"evidence_required_for_completion","message":"hint: avoid _too_long"}}"#.to_string(),
                },
                "완료 근거가 필요합니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"error":{"code":"invalid_work_item_evidence_too_long","message":"evidenceRef exceeds 1000 characters"}}"#.to_string(),
                },
                "완료 근거가 허용 길이를 초과했습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"error":{"code":"invalid_work_items_batch","message":"batch conflict"}}"#.to_string(),
                },
                "작업 항목을 변경하지 못했습니다 (HTTP 400)",
            ),
            (
                DeskError::HttpStatus {
                    status: 400,
                    message: r#"{"code":"invalid_work_item_status"}"#.to_string(),
                },
                "요청한 작업 상태로 변경할 수 없습니다",
            ),
            (
                DeskError::HttpStatus {
                    status: 403,
                    message: "forbidden".to_string(),
                },
                "권한이 없습니다",
            ),
            (
                DeskError::Protocol("missing workItems".to_string()),
                "서버 응답 형식이 올바르지 않아",
            ),
        ];
        for (err, expected_ko) in cases {
            let rendered = format_work_item_error_ko(&err);
            assert!(
                rendered.contains(expected_ko),
                "expected '{expected_ko}' in '{rendered}'"
            );
            assert!(
                !rendered.contains("connection refused")
                    && !rendered.contains("missing workItems")
                    && !rendered.contains("work_item_not_found")
                    && !rendered.contains("forbidden"),
                "raw english error leaked: {rendered}"
            );
        }
    }

    #[test]
    fn attach_retry_backend_calls_only_attach_retry_and_never_resolves_af_items() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);

        let base_url = runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let req_log = Arc::clone(&req_log);
                    tokio::spawn(async move {
                        let mut raw_bytes = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end: Option<usize> = None;
                        let mut content_length: usize = 0;
                        loop {
                            let n = stream.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            raw_bytes.extend_from_slice(&chunk[..n]);
                            if header_end.is_none()
                                && let Some(pos) =
                                    raw_bytes.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&raw_bytes[..pos]);
                                for line in headers.lines() {
                                    if let Some((name, value)) = line.split_once(':')
                                        && name.trim().eq_ignore_ascii_case("content-length")
                                    {
                                        content_length = value.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && raw_bytes.len() >= end + content_length
                            {
                                break;
                            }
                        }
                        let raw = String::from_utf8_lossy(&raw_bytes).into_owned();
                        let first_line = raw.lines().next().unwrap_or("").to_string();
                        let body = header_end
                            .map(|end| {
                                let slice_end = (end + content_length).min(raw_bytes.len());
                                String::from_utf8_lossy(&raw_bytes[end..slice_end]).into_owned()
                            })
                            .unwrap_or_default();
                        req_log.lock().expect("log").push((first_line.clone(), body));
                        let (status, payload) = if first_line.starts_with("POST /api/af/attach/retry ")
                        {
                            ("200 OK", r#"{"ok":true,"cleared":["stalled"]}"#)
                        } else if first_line.starts_with("GET /api/snapshot ") {
                            (
                                "200 OK",
                                r#"{"seq":1,"serverVersion":"1","generatedAt":"2026-12-06T00:00:00Z","settings":{},"projects":[],"sessions":[],"inbox":[],"runner":{"state":"connected"}}"#,
                            )
                        } else {
                            (
                                "500 Internal Server Error",
                                r#"{"error":{"code":"unexpected_endpoint","message":"forbidden"}}"#,
                            )
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            format!("http://127.0.0.1:{}", addr.port())
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);
        let client = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

        let af_item = InboxItemView {
            id: "af:proj-1:card:42:attach_stalled".to_string(),
            kind: "attach_stalled".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "워커 연결 멈춤".to_string(),
            body: String::new(),
            project_id: Some("proj-1".to_string()),
            session_id: None,
            request_id: None,
            is_factory_paused: false,
        };
        backend.decide_inbox(af_item.clone(), true);
        backend.dismiss_inbox(af_item.id.clone());
        backend.retry_af_attach(
            "non-af-1".to_string(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:42".to_string(),
            },
        );
        backend.retry_af_attach(
            af_item.id.clone(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:42".to_string(),
            },
        );

        let mut saw_decide_err = false;
        let mut saw_dismiss_err = false;
        let mut saw_non_af_retry_err = false;
        let mut saw_attach_ok = false;
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline
                && !(saw_decide_err && saw_dismiss_err && saw_non_af_retry_err && saw_attach_ok)
            {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg {
                        BackendMsg::InboxActionResult { item_id, result }
                            if item_id == af_item.id =>
                        {
                            let err = result.expect_err("af item must be rejected");
                            if err.contains("읽기 전용") {
                                saw_decide_err = true;
                            } else if err.contains("숨길 수 없습니다") {
                                saw_dismiss_err = true;
                            }
                        }
                        BackendMsg::AttachRetryResult { item_id, result }
                            if item_id == "non-af-1" =>
                        {
                            assert!(result.is_err());
                            saw_non_af_retry_err = true;
                        }
                        BackendMsg::AttachRetryResult { item_id, result }
                            if item_id == af_item.id =>
                        {
                            let ok = result.expect("attach retry succeeds");
                            assert!(ok.contains("정체 멈춤"), "unexpected summary: {ok}");
                            saw_attach_ok = true;
                        }
                        _ => {}
                    }
                }
            }
        });

        assert!(saw_decide_err, "decide_inbox must reject af: item locally");
        assert!(
            saw_dismiss_err,
            "dismiss_inbox must reject af: item locally"
        );
        assert!(
            saw_non_af_retry_err,
            "retry_af_attach must reject non-af item locally"
        );
        assert!(
            saw_attach_ok,
            "retry_af_attach must succeed via /api/af/attach/retry"
        );

        let logged = requests.lock().expect("log");
        assert!(
            logged.iter().all(|(line, _)| !line.contains("/api/inbox/")),
            "must never call /api/inbox/* for af: items: {logged:?}"
        );
        let retry_calls: Vec<&(String, String)> = logged
            .iter()
            .filter(|(line, _)| line.starts_with("POST /api/af/attach/retry "))
            .collect();
        assert_eq!(retry_calls.len(), 1);
        let sent_json: serde_json::Value = serde_json::from_str(&retry_calls[0].1).unwrap();
        assert_eq!(
            sent_json,
            serde_json::json!({ "project": "proj-1", "card": "card:42" })
        );
    }

    #[test]
    fn new_session_modal_submit_wires_all_fields_without_worktree_mode() {
        use crate::model_picker::{ModelSelection, PickerModelOption, PickerProvider};
        use crate::new_session_modal::{NewSessionState, ProjectOption};
        use desk_protocol::{
            AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation,
            ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
            ProviderAccountWithStatus,
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut state = NewSessionState::default();
        state.sync_options(
            vec![ProjectOption {
                id: "p1".to_string(),
                name: "Demo".to_string(),
            }],
            vec!["claude".to_string()],
        );
        state.sync_picker_providers(vec![PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "opus".to_string(),
                label: "Claude Opus".to_string(),
                resolved_id: None,
                description: None,
                efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                default_effort: Some("medium".to_string()),
                is_default: true,
            }],
        }]);
        state.sync_accounts(vec![ProviderAccountWithStatus {
            account: ProviderAccount {
                id: "acc-1".to_string(),
                provider_kind: "claude".to_string(),
                label: "Primary".to_string(),
                default_display_number: None,
                display_alias: None,
                auth_generation: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::HostDefault,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled: true,
                priority: 0,
                default_model: None,
                default_effort: None,
                created_at: "2026-12-06T00:00:00Z".to_string(),
                updated_at: "2026-12-06T00:00:00Z".to_string(),
                archived_at: None,
            },
            status: ProviderAccountStatus {
                account_id: "acc-1".to_string(),
                auth_state: AccountAuthState::Ready,
                verification_state: None,
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: None,
                failure_class: None,
                usage: None,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: None,
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalAndCloud,
                error_message: None,
            },
        }]);
        state.select_model(ModelSelection {
            service_tier: None,
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
        });
        state.cycle_account();
        state
            .composer
            .replace_text_in_range(None, "작업 폴더에서 새 대화 시작");

        let submit = state.build_submit().expect("submit payload");
        let built_req = build_new_session_start_request(submit.clone());
        assert_eq!(built_req.project_id.as_deref(), Some("p1"));
        assert_eq!(built_req.provider.as_deref(), Some("claude"));
        assert_eq!(built_req.model.as_deref(), Some("opus"));
        assert_eq!(built_req.effort.as_deref(), Some("high"));
        assert_eq!(built_req.account_id.as_deref(), Some("acc-1"));
        assert_eq!(
            built_req.text.as_deref(),
            Some("작업 폴더에서 새 대화 시작")
        );
        assert_eq!(built_req.create_worktree, None);
        assert_eq!(built_req.work_key, None);
        assert_eq!(built_req.issue, None);

        let mut linked_submit = submit.clone();
        linked_submit.work_key = Some("issue:42".to_string());
        linked_submit.issue = Some(desk_protocol::StartSessionIssueRef {
            number: 42,
            url: "https://github.com/acme/desk/issues/42".to_string(),
            title: "Login crash".to_string(),
        });
        let linked_req = build_new_session_start_request(linked_submit.clone());
        assert_eq!(linked_req.work_key.as_deref(), Some("issue:42"));
        assert_eq!(linked_req.issue, linked_submit.issue);

        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let base_url = runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let req_log = Arc::clone(&req_log);
                    tokio::spawn(async move {
                        let mut raw_bytes = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end: Option<usize> = None;
                        let mut content_length: usize = 0;
                        loop {
                            let n = stream.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            raw_bytes.extend_from_slice(&chunk[..n]);
                            if header_end.is_none()
                                && let Some(pos) =
                                    raw_bytes.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&raw_bytes[..pos]);
                                for line in headers.lines() {
                                    if let Some((name, value)) = line.split_once(':')
                                        && name.trim().eq_ignore_ascii_case("content-length")
                                    {
                                        content_length = value.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && raw_bytes.len() >= end + content_length
                            {
                                break;
                            }
                        }
                        let raw = String::from_utf8_lossy(&raw_bytes).into_owned();
                        let first_line = raw.lines().next().unwrap_or("").to_string();
                        let body = header_end
                            .map(|end| {
                                let slice_end = (end + content_length).min(raw_bytes.len());
                                String::from_utf8_lossy(&raw_bytes[end..slice_end]).into_owned()
                            })
                            .unwrap_or_default();
                        req_log.lock().expect("log").push((first_line.clone(), body));
                        let (status, payload) = if first_line.starts_with("POST /api/sessions ") {
                            ("201 Created", r#"{"status":"started","sessionId":"sess-1"}"#)
                        } else if first_line.starts_with("GET /api/snapshot ") {
                            (
                                "200 OK",
                                r#"{"seq":1,"serverVersion":"1","generatedAt":"2026-12-06T00:00:00Z","settings":{},"projects":[],"sessions":[],"inbox":[],"runner":{"state":"connected"}}"#,
                            )
                        } else {
                            (
                                "500 Internal Server Error",
                                r#"{"error":{"code":"unexpected_endpoint","message":"forbidden"}}"#,
                            )
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            format!("http://127.0.0.1:{}", addr.port())
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);
        let client = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        backend.connect_client_with_host_state(
            client,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            Some(HostMode::Normal),
            None,
        );

        backend.start_session(submit);

        let mut started_ok = false;
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline && !started_ok {
                if let Ok(Ok(BackendMsg::SessionStarted(res))) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    assert!(matches!(res, Ok(StartSessionOutcome::Started { .. })));
                    started_ok = true;
                }
            }
        });
        assert!(started_ok, "expected BackendMsg::SessionStarted");

        let logged = requests.lock().expect("log");
        let post_calls: Vec<&(String, String)> = logged
            .iter()
            .filter(|(line, _)| line.starts_with("POST /api/sessions "))
            .collect();
        assert_eq!(post_calls.len(), 1);
        let sent_json: serde_json::Value = serde_json::from_str(&post_calls[0].1).unwrap();
        assert_eq!(sent_json["projectId"], "p1");
        assert_eq!(sent_json["provider"], "claude");
        assert_eq!(sent_json["model"], "opus");
        assert_eq!(sent_json["effort"], "high");
        assert_eq!(sent_json["accountId"], "acc-1");
        assert_eq!(sent_json["input"]["text"], "작업 폴더에서 새 대화 시작");
        assert_eq!(sent_json["workspace"], serde_json::json!({}));
    }

    #[cfg(unix)]
    #[test]
    fn qa_create_request_resolves_real_git_head_sha_and_fails_closed_without_head() {
        use std::fs;
        use std::io::{BufRead, BufReader};
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command, Stdio};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
        static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        struct ServerHandle {
            port: u16,
            child: Child,
            _guard: TempDirGuard,
        }
        impl Drop for ServerHandle {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        let server_bin = crate::test_server_bin::af_desk_server_bin();
        let migrations_dir = crate::test_server_bin::migrations_dir();

        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-gpui-qa-g22-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let (data_dir, lock_home, fake_home) = (
            root.join("data"),
            root.join("lock-home"),
            root.join("fake-home"),
        );
        for d in [&data_dir, &lock_home, &fake_home] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let guard = TempDirGuard(root.clone());

        let mut child = Command::new(&server_bin)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--data-dir",
                data_dir.to_str().expect("data utf8"),
                "--migrations-dir",
                migrations_dir.to_str().expect("migrations utf8"),
                "--lock-home",
                lock_home.to_str().expect("lock utf8"),
            ])
            .env("AFDESK_TOKEN", TEST_TOKEN)
            .env("AFDESK_HOME", &root)
            .env("AF_DESK_HOME", &root)
            .env("HOME", &fake_home)
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env_remove("AGY_HOME")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn af-desk-server");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(
            reader.read_line(&mut line).expect("read ready") > 0,
            "server exited early"
        );
        let ready: serde_json::Value = serde_json::from_str(line.trim()).expect("ready json");
        let srv = ServerHandle {
            port: ready["port"].as_u64().expect("port") as u16,
            child,
            _guard: guard,
        };

        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        rt.block_on(async {
            for _ in 0..40 {
                if DeskClient::probe_health(&format!("http://127.0.0.1:{}", srv.port))
                    .await
                    .is_ok()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("server health timeout");
        });

        let repo_dir = root.join("real-repo");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");
        let run_git = |dir: &Path, args: &[&str]| -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.name", "QA Tester"]);
        run_git(&repo_dir, &["config", "user.email", "qa@example.com"]);
        fs::write(repo_dir.join("README.md"), "real commit\n").expect("write readme");
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init qa commit"]);
        let head_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
        assert!(desk_protocol::qa::is_valid_qa_commit_sha(&head_sha));

        let unborn_dir = root.join("unborn-repo");
        fs::create_dir_all(&unborn_dir).expect("mkdir unborn");
        run_git(&unborn_dir, &["init", "-b", "main"]);

        let archived_dir = root.join("archived-repo");
        fs::create_dir_all(&archived_dir).expect("mkdir archived");
        run_git(&archived_dir, &["init", "-b", "main"]);
        run_git(&archived_dir, &["config", "user.name", "QA Tester"]);
        run_git(&archived_dir, &["config", "user.email", "qa@example.com"]);
        fs::write(archived_dir.join("README.md"), "archived\n").expect("write archived readme");
        run_git(&archived_dir, &["add", "."]);
        run_git(&archived_dir, &["commit", "-m", "archived commit"]);

        let create_project = |name: &str, path: &Path| -> String {
            let body = serde_json::json!({
                "name": name,
                "path": path.display().to_string()
            })
            .to_string();
            let req = format!(
                "POST /api/projects HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                srv.port,
                body.len(),
                body
            );
            let raw_resp = rt.block_on(async {
                let mut stream = TcpStream::connect(("127.0.0.1", srv.port))
                    .await
                    .expect("connect");
                stream.write_all(req.as_bytes()).await.expect("write");
                let mut buf = Vec::new();
                stream.read_to_end(&mut buf).await.expect("read");
                String::from_utf8(buf).expect("utf8")
            });
            let resp_body = raw_resp.split("\r\n\r\n").nth(1).expect("body");
            let parsed: serde_json::Value = serde_json::from_str(resp_body).expect("json");
            parsed["project"]["id"].as_str().expect("pid").to_string()
        };

        let pid_real = create_project("RealGitRepo", &repo_dir);
        let pid_unborn = create_project("UnbornGitRepo", &unborn_dir);
        let pid_archived = create_project("ArchivedGitRepo", &archived_dir);

        let archive_req = format!(
            "DELETE /api/projects/{pid_archived} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n",
            srv.port
        );
        let archive_resp = rt.block_on(async {
            let mut stream = TcpStream::connect(("127.0.0.1", srv.port))
                .await
                .expect("connect");
            stream
                .write_all(archive_req.as_bytes())
                .await
                .expect("write");
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await.expect("read");
            String::from_utf8(buf).expect("utf8")
        });
        assert!(
            archive_resp.starts_with("HTTP/1.1 200"),
            "archive project failed: {archive_resp}"
        );

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(rt.clone(), tx);
        let client = DeskClient::new(
            DeskConfig::new(format!("http://127.0.0.1:{}", srv.port), TEST_TOKEN).expect("cfg"),
        )
        .expect("client");
        *backend.client_slot.lock().expect("client slot") = Some(client.clone());

        backend.create_qa_request(
            pid_real.clone(),
            "run-real-head".to_string(),
            vec![QaPlatform::Android, QaPlatform::Ios],
        );

        let mut saw_loaded = false;
        let mut saw_ok = false;
        rt.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            while tokio::time::Instant::now() < deadline && (!saw_loaded || !saw_ok) {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg {
                        BackendMsg::QaRequestsLoaded {
                            result: Ok(reqs), ..
                        } => {
                            assert_eq!(reqs.len(), 1);
                            assert_eq!(reqs[0].commit_sha, head_sha);
                            assert_ne!(reqs[0].commit_sha, "0000000");
                            saw_loaded = true;
                        }
                        BackendMsg::QaActionResult(res) => {
                            res.expect("create_qa_request must succeed");
                            saw_ok = true;
                        }
                        _ => {}
                    }
                }
            }
        });
        assert!(
            saw_loaded && saw_ok,
            "expected QaRequestsLoaded and QaActionResult(Ok)"
        );

        let stored = rt
            .block_on(client.list_qa_requests(Some(&pid_real), Some("run-real-head")))
            .expect("list persisted qa requests");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].commit_sha, head_sha);
        assert_ne!(stored[0].commit_sha, "0000000");

        backend.create_qa_request(
            pid_unborn.clone(),
            "run-unborn".to_string(),
            vec![QaPlatform::Android],
        );
        let unborn_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("unborn timeout")
            .expect("unborn msg");
        match unborn_msg {
            BackendMsg::QaActionResult(Err(err)) => {
                assert!(
                    err.starts_with("서버가 QA 대상 커밋을 확인하지 못했습니다: ")
                        && err.contains("no commits"),
                    "unexpected error message: {err}"
                );
            }
            _ => panic!("expected QaActionResult(Err) for unborn repo"),
        }
        let unborn_reqs = rt
            .block_on(client.list_qa_requests(Some(&pid_unborn), None))
            .expect("list unborn");
        assert!(unborn_reqs.is_empty());

        backend.create_qa_request(
            pid_archived.clone(),
            "run-archived".to_string(),
            vec![QaPlatform::Android],
        );
        let archived_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("archived timeout")
            .expect("archived msg");
        match archived_msg {
            BackendMsg::QaActionResult(Err(err)) => {
                assert_eq!(
                    err,
                    "보관된 프로젝트라 커밋 SHA를 확인할 수 없어 QA 요청을 만들지 못했습니다."
                );
            }
            _ => panic!("expected QaActionResult(Err) for archived project"),
        }
        let archived_reqs = rt
            .block_on(client.list_qa_requests(Some(&pid_archived), None))
            .expect("list archived");
        assert!(archived_reqs.is_empty());

        backend.create_qa_request(
            "missing-proj-3220".to_string(),
            "run-missing".to_string(),
            vec![QaPlatform::Android],
        );
        let missing_msg = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx.recv()).await })
            .expect("missing timeout")
            .expect("missing msg");
        match missing_msg {
            BackendMsg::QaActionResult(Err(err)) => {
                assert_eq!(
                    err,
                    "서버에서 프로젝트를 찾을 수 없어 QA 요청을 만들지 못했습니다."
                );
            }
            _ => panic!("expected QaActionResult(Err) for missing project"),
        }
    }

    #[test]
    fn qa_create_request_omits_commit_sha_without_snapshot_and_formats_refusals() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (addr, req_rx) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let (body_tx, body_rx) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                let mut captured_post = None;
                for _ in 0..2 {
                    let (mut stream, _) = listener.accept().await.expect("accept");
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let n = stream.read(&mut tmp).await.expect("read");
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        let s = String::from_utf8_lossy(&buf);
                        if let Some(idx) = s.find("\r\n\r\n") {
                            let head = &s[..idx];
                            let content_len = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if buf.len() >= idx + 4 + content_len {
                                break;
                            }
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).into_owned();
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("POST /api/qa/requests ") {
                        captured_post = Some(req);
                        let resp_body = r#"{"request":{"requestId":"qa-1","projectId":"proj-remote","afRun":"run-remote","commitSha":"abcdef123456","suiteId":"af-mobile-smoke","requiredPlatforms":["android"],"payloadSha256":"sha","state":"draft","attempts":[]}}"#;
                        let resp = format!(
                            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        stream.write_all(resp.as_bytes()).await.expect("write");
                    } else if first_line.starts_with("GET /api/qa/requests?") {
                        let resp_body = r#"{"requests":[{"requestId":"qa-1","projectId":"proj-remote","afRun":"run-remote","commitSha":"abcdef123456","suiteId":"af-mobile-smoke","requiredPlatforms":["android"],"payloadSha256":"sha","state":"draft","attempts":[]}]}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        stream.write_all(resp.as_bytes()).await.expect("write");
                    } else {
                        panic!("unexpected request while creating QA request: {first_line}");
                    }
                }
                let _ = body_tx.send(captured_post.expect("POST /api/qa/requests captured"));
            });
            (addr, body_rx)
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(rt.clone(), tx);
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "test-tok").expect("cfg"))
                .expect("client");
        *backend.client_slot.lock().expect("client slot") = Some(client);

        backend.create_qa_request(
            "proj-remote".to_string(),
            "run-remote".to_string(),
            vec![QaPlatform::Android],
        );

        let mut saw_loaded = false;
        let mut saw_ok = false;
        rt.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline && (!saw_loaded || !saw_ok) {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg {
                        BackendMsg::QaRequestsLoaded {
                            result: Ok(reqs), ..
                        } => {
                            assert_eq!(reqs.len(), 1);
                            assert_eq!(reqs[0].commit_sha, "abcdef123456");
                            saw_loaded = true;
                        }
                        BackendMsg::QaActionResult(res) => {
                            res.expect("expected QaActionResult(Ok)");
                            saw_ok = true;
                        }
                        _ => {}
                    }
                }
            }
        });
        assert!(saw_loaded && saw_ok);

        let raw_post = rt.block_on(req_rx).expect("captured post");
        let raw_body = raw_post.split("\r\n\r\n").nth(1).expect("post body");
        let parsed: serde_json::Value = serde_json::from_str(raw_body).expect("post json");
        let obj = parsed.as_object().expect("json object");
        assert!(!obj.contains_key("commitSha"));
        assert_eq!(parsed["projectId"], "proj-remote");
        assert_eq!(parsed["afRun"], "run-remote");

        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"commit_sha_unavailable","message":"Project directory does not exist on server; cannot resolve commitSha"}}"#.to_string(),
            }),
            "서버가 QA 대상 커밋을 확인하지 못했습니다: Project directory does not exist on server; cannot resolve commitSha"
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"commit_sha_unavailable"}}"#.to_string(),
            }),
            "서버가 QA 대상 커밋을 확인하지 못했습니다."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 504,
                message: r#"{"error":{"code":"commit_sha_timeout","message":"Timed out resolving git HEAD commit SHA for project"}}"#.to_string(),
            }),
            "서버가 프로젝트의 Git HEAD 커밋을 찾는 중 시간이 초과되어 QA 요청을 만들지 못했습니다."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 502,
                message: r#"{"error":{"code":"commit_sha_resolution_failed","message":"Failed to execute git to resolve project HEAD"}}"#.to_string(),
            }),
            "서버가 Git을 실행하지 못해 커밋 SHA를 확인하지 못했습니다. 서버의 Git 환경을 확인해 주세요."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"project_archived","message":"Project is archived; cannot resolve commitSha"}}"#.to_string(),
            }),
            "보관된 프로젝트라 커밋 SHA를 확인할 수 없어 QA 요청을 만들지 못했습니다."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 404,
                message: r#"{"error":{"code":"project_not_found","message":"Project not found"}}"#
                    .to_string(),
            }),
            "서버에서 프로젝트를 찾을 수 없어 QA 요청을 만들지 못했습니다."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"pr_required","message":"No PR SHA"}}"#.to_string(),
            }),
            "이 실행에 연결된 PR 커밋이 없어 QA 요청을 만들지 못했습니다."
        );
        assert_eq!(
            format_qa_request_error(&DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"commit_sha_mismatch","message":"Mismatch"}}"#
                    .to_string(),
            }),
            "PR 커밋 SHA가 일치하지 않아 QA 요청을 만들지 못했습니다."
        );
        let internal_err = format_qa_request_error(&DeskError::HttpStatus {
            status: 500,
            message:
                r#"{"error":{"code":"internal","message":"projection corrupt secret-token-value"}}"#
                    .to_string(),
        });
        assert_eq!(
            internal_err,
            "QA 요청을 만들지 못했습니다. 잠시 후 다시 시도하세요."
        );
        assert!(!internal_err.contains("projection corrupt"));
        assert!(!internal_err.contains("secret-token-value"));
        let transport_err = format_qa_request_error(&DeskError::Transport(
            "http://127.0.0.1:9999?token=secret-token-value".to_string(),
        ));
        assert_eq!(
            transport_err,
            "QA 요청을 만들지 못했습니다. 잠시 후 다시 시도하세요."
        );
        assert!(!transport_err.contains("secret-token-value"));
    }

    fn old_result<T>() -> Result<T, String> {
        Err("old connection".to_string())
    }

    fn bot_and_room_results() -> Vec<BackendMsg> {
        let now = Instant::now();
        vec![
            BackendMsg::BotsLoaded {
                connection: 0,
                estop: false,
                bots: Vec::new(),
                requested_at: now,
            },
            BackendMsg::BotDeleted {
                connection: 0,
                bot_id: "bot-1".to_string(),
                result: old_result(),
            },
            BackendMsg::BotCreated(old_result()),
            BackendMsg::BotScopeLoaded {
                bot_id: "bot-1".to_string(),
                runs: Vec::new(),
                genui_blocks: Vec::new(),
                routines: Vec::new(),
                workflows: Vec::new(),
                workflow_runs: Vec::new(),
                detail_loaded: true,
                settings: None,
                requested_at: now,
                provider_preference: None,
                provider_binding: None,
                subagent_config: None,
                integrations: Vec::new(),
                automations: Vec::new(),
                skills: Vec::new(),
                tone_file: None,
            },
            BackendMsg::BotMessagesLoaded {
                bot_id: "bot-1".to_string(),
                requested_conversation_id: None,
                request_generation: None,
                messages: Vec::new(),
                requested_at: now,
            },
            BackendMsg::BotMessagesPageLoaded {
                bot_id: "bot-1".to_string(),
                requested_conversation_id: None,
                request_generation: None,
                before_seq: None,
                requested_at: now,
                result: old_result(),
            },
            BackendMsg::RoomsLoaded(old_result()),
            BackendMsg::RoomDetailLoaded(old_result()),
            BackendMsg::RoomActionResult(old_result()),
            BackendMsg::RoomMembersSaved {
                room_id: "room-1".to_string(),
                request_id: 1,
                result: old_result(),
            },
            BackendMsg::RoomMessagesPageLoaded {
                room_id: "room-1".to_string(),
                before_seq: None,
                result: old_result(),
            },
            BackendMsg::RoomCardCommitted {
                card_id: "card-1".to_string(),
                fallback_bot_id: None,
                result: old_result(),
            },
            BackendMsg::RoomCreated(old_result()),
            BackendMsg::RoomArchived {
                generation: 0,
                result: old_result(),
            },
            BackendMsg::BotModelPatchFailed {
                bot_id: "bot-1".to_string(),
                message: "old connection".to_string(),
            },
            BackendMsg::BotMemoryChanged {
                bot_id: "bot-1".to_string(),
            },
            BackendMsg::BotPageChanged {
                bot_id: "bot-1".to_string(),
                page_id: "page-1".to_string(),
                revoked: true,
            },
            BackendMsg::BotImportCommitted(old_result()),
            BackendMsg::RoutineSaved(old_result()),
            BackendMsg::WorkflowSaved(old_result()),
            BackendMsg::WorkflowClashed {
                latest: Box::default(),
                labels: Vec::new(),
            },
            BackendMsg::BotSkillsLoaded {
                bot_id: "bot-1".to_string(),
                skills: Vec::new(),
            },
            BackendMsg::BotToneLoaded {
                bot_id: "bot-1".to_string(),
                tone_file: None,
            },
            BackendMsg::BotBindingsLoaded {
                bot_id: "bot-1".to_string(),
                bindings: Vec::new(),
            },
            BackendMsg::BotBrowserStep(BotBrowserStepEvent::default()),
            BackendMsg::BotBrowserScreenshot {
                event: BotBrowserScreenshotEvent::default(),
                png_bytes: None,
            },
            BackendMsg::BotBrowserWall(BotBrowserWallEvent::default()),
            BackendMsg::BotBrowserWallResolved {
                bot_id: "bot-1".to_string(),
                run_id: Some("run-1".to_string()),
            },
            BackendMsg::BotApprovalCardsLoaded(Vec::new()),
            BackendMsg::BotsActionResult(old_result()),
            BackendMsg::BotPromptResult(old_result()),
            BackendMsg::BotSendReadOnly,
            BackendMsg::BotsError(Some("old connection".to_string())),
            BackendMsg::BotsBusy(true),
            BackendMsg::FactoryChanged("project-1".to_string()),
            BackendMsg::FactoryStopChanged,
        ]
    }

    #[test]
    fn only_a_device_scope_refusal_locks_bot_sending() {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::new(runtime), ui_tx);
        let (_, tx) = backend.scoped_client();
        let http = |status, message: String| DeskError::HttpStatus { status, message };
        let refusal = |status, code: &str, message: &str| {
            http(
                status,
                serde_json::json!({ "error": { "code": code, "message": message } }).to_string(),
            )
        };
        let device = "This endpoint is not permitted for this mobile session.";
        for (err, locks) in [
            (refusal(403, "forbidden", device), true),
            (refusal(403, "forbidden", "Local owner only."), false),
            (
                refusal(
                    403,
                    "forbidden",
                    "File export is not permitted for this mobile session.",
                ),
                false,
            ),
            (
                http(
                    403,
                    serde_json::json!({
                        "error": { "code": "forbidden", "message": "Local owner only." },
                        "detail": device,
                    })
                    .to_string(),
                ),
                false,
            ),
            (http(403, format!("\"forbidden\" {device}")), false),
            (refusal(403, "estop_active", device), false),
            (refusal(409, "forbidden", device), false),
            (DeskError::Transport("connection refused".into()), false),
        ] {
            let text = backend.runtime.block_on(bot_send_failure(&tx, &err));
            let locked = matches!(
                rx.try_recv().ok(),
                Some(BackendMsg::Scoped { msg, .. }) if matches!(*msg, BackendMsg::BotSendReadOnly)
            );
            assert_eq!(locked, locks, "{err}");
            assert_eq!(text == crate::bots_pane::READ_ONLY_SEND_NOTICE, locks);
            if matches!(err, DeskError::Transport(_)) {
                assert_eq!(text, BOT_SEND_OFFLINE_KO);
            }
        }
    }

    #[test]
    fn connector_and_mcp_results_from_a_replaced_connection_never_reach_the_ui() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), ui_tx);
        let old_connection = backend.connection_generation();
        let (_, old_tx) = backend.scoped_client();
        let samples = || {
            vec![
                BackendMsg::ConnectorsLoaded(Err("old".to_string())),
                BackendMsg::ConnectorUpserted {
                    request_gen: 1,
                    result: Err("old".to_string()),
                },
                BackendMsg::ConnectorOAuthStarted {
                    request_gen: 1,
                    result: Err("old".to_string()),
                },
                BackendMsg::ConnectorActionDone(Err("old".to_string())),
                BackendMsg::McpMarketplaceInstalled {
                    request_id: Some(1),
                    result: Err("old".to_string()),
                },
            ]
        };
        for msg in samples() {
            assert!(old_tx.try_send(msg).is_ok());
        }
        backend.upsert_and_test_connector(
            2,
            UpsertConnectorRequest {
                id: "slack-primary".to_string(),
                kind: ExternalConnectorKind::Slack,
                label: "old".to_string(),
                transport_mode: desk_protocol::ConnectorTransportMode::Socket,
                account_label: None,
                allowlist: None,
                secrets: None,
            },
        );
        backend.start_connector_oauth(
            2,
            "gmail-primary".to_string(),
            OAuthStartRequest {
                kind: ExternalConnectorKind::Gmail,
                label: None,
                client_id: None,
                client_secret: None,
                mode: "loopback".to_string(),
                include_send_scope: None,
            },
        );
        backend.complete_connector_oauth(
            2,
            "gmail-primary".to_string(),
            OAuthCompleteRequest {
                state: "s".to_string(),
                code: Some("c".to_string()),
                redirect_url: None,
                account_label: None,
            },
        );
        backend.install_mcp_marketplace(
            1,
            McpMarketplaceInstallRequest {
                intent_id: "old-intent".to_string(),
                expected_intent_hash: "old-hash".to_string(),
                confirmed_by_owner: true,
                secrets: std::collections::BTreeMap::new(),
                sync_native_files: false,
                target_providers: None,
                target_bot_ids: None,
                config_values: None,
            },
        );

        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9", "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let current = backend.connection_generation();
        assert_ne!(old_connection, current);

        let mut scoped_count = 0;
        let mut delivered = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            let BackendMsg::Scoped { connection, .. } = &msg else {
                panic!("unscoped connector/mcp result from replaced connection");
            };
            assert_eq!(*connection, old_connection);
            scoped_count += 1;
            delivered.extend(msg.for_connection(current));
        }
        assert_eq!(scoped_count, 9);
        assert!(delivered.is_empty());

        let (_, fresh_tx) = backend.scoped_client();
        for msg in samples() {
            assert!(fresh_tx.try_send(msg).is_ok());
        }
        let mut fresh = 0;
        while let Ok(msg) = rx.try_recv() {
            assert!(msg.for_connection(current).is_some());
            fresh += 1;
        }
        assert_eq!(fresh, 5);
    }

    #[test]
    fn bot_and_room_results_from_a_replaced_connection_never_reach_the_ui() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), ui_tx);
        let old_connection = backend.connection_generation();
        let (_, old_tx) = backend.scoped_client();
        let results = bot_and_room_results();
        let named = results.len();
        for msg in results {
            assert!(old_tx.try_send(msg).is_ok());
        }
        backend.delete_bot("bot-1".to_string());
        backend.toggle_bots_estop(true);
        backend.patch_bot_model("bot-1".to_string(), None, None);
        backend.create_room(CreateRoomRequest {
            room_id: None,
            name: "old room".to_string(),
            mode: "chat".to_string(),
            coordinator_bot_id: None,
            member_bot_ids: Vec::new(),
            max_hops: None,
            starter_prompt: None,
        });
        backend.approve_and_commit_bot_import(InstallIntentPreview::default(), Vec::new(), 0);
        backend.create_bot_routine("bot-1".to_string(), CreateBotRoutineRequest::default());
        backend.patch_bot_workflow(
            "bot-1".to_string(),
            Box::default(),
            PatchBotWorkflowRequest::default(),
        );
        backend.run_bot_inline_prompt("bot-1".to_string(), "old choice".to_string());
        let producers = [
            "BotDeleted",
            "BotsActionResult",
            "BotModelPatchFailed",
            "RoomCreated",
            "BotImportCommitted",
            "RoutineSaved",
            "WorkflowSaved",
            "BotPromptResult",
        ];

        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9", "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let current = backend.connection_generation();
        assert_ne!(old_connection, current);

        let mut scoped = 0;
        let mut produced = Vec::new();
        let mut delivered = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            let BackendMsg::Scoped {
                connection,
                msg: inner,
            } = &msg
            else {
                panic!("unscoped result from the replaced connection");
            };
            assert_eq!(*connection, old_connection);
            scoped += 1;
            if scoped > named {
                produced.push(backend_msg_name(inner));
            }
            delivered.extend(msg.for_connection(current));
        }
        assert_eq!(scoped, named + producers.len());
        assert_eq!(produced, producers);
        assert!(delivered.is_empty());

        let (_, fresh_tx) = backend.scoped_client();
        for msg in bot_and_room_results() {
            assert!(fresh_tx.try_send(msg).is_ok());
        }
        let mut fresh = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            let unwrapped = msg
                .for_connection(current)
                .expect("current connection result");
            assert!(!matches!(unwrapped, BackendMsg::Scoped { .. }));
            fresh.push(backend_msg_name(&unwrapped));
        }
        assert_eq!(fresh.len(), named);
        for name in &producers[2..] {
            assert!(fresh.contains(name));
        }
    }

    #[test]
    fn work_items_messages_from_replaced_connection_are_dropped_by_scoped_tx() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), ui_tx);
        let old_connection = backend.connection_generation();
        let (_, old_tx) = backend.scoped_client();
        let stale_update = BackendMsg::WorkItemsUpdated {
            session_id: "s-1".to_string(),
            request_seq: 1,
            kind: WorkItemsUpdateKind::Load,
            target_item_id: None,
            idempotency_key: None,
            result: Ok((Vec::new(), Some(5))),
        };
        let stale_history = BackendMsg::WorkItemHistoryLoaded {
            session_id: "s-1".to_string(),
            request_seq: 1,
            result: Ok(Vec::new()),
        };
        assert!(stale_update.is_connection_scoped());
        assert!(stale_history.is_connection_scoped());
        assert!(old_tx.try_send(stale_update).is_ok());
        assert!(old_tx.try_send(stale_history).is_ok());

        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9", "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let current = backend.connection_generation();
        assert_ne!(old_connection, current);

        let mut scoped = 0;
        while let Ok(msg) = rx.try_recv() {
            let BackendMsg::Scoped { connection, .. } = &msg else {
                panic!("unscoped work-item result from replaced connection");
            };
            assert_eq!(*connection, old_connection);
            scoped += 1;
            assert!(msg.for_connection(current).is_none());
        }
        assert_eq!(scoped, 2);

        let (_, fresh_tx) = backend.scoped_client();
        assert!(
            fresh_tx
                .try_send(BackendMsg::WorkItemHistoryLoaded {
                    session_id: "s-1".to_string(),
                    request_seq: 2,
                    result: Ok(Vec::new()),
                })
                .is_ok()
        );
        let msg = rx.try_recv().expect("fresh history message");
        assert!(msg.for_connection(current).is_some());
    }

    #[test]
    fn a_refused_host_start_is_told_without_the_raw_server_answer() {
        let refused = |status, code: &str| {
            format_host_resume_error(&DeskError::HttpStatus {
                status,
                message: serde_json::json!({
                    "error": {"code": code, "message": "Command failed: /bin/sh -c secret"}
                })
                .to_string(),
            })
        };
        assert!(refused(502, "host_resume_failed").starts_with("다시 시작하는 명령이 실패했어요"));
        assert!(refused(500, "host_resume_unavailable").starts_with("이 서버는 앱에서"));
        assert!(refused(409, "host_resume_forbidden").starts_with("이미 다시 시작하는 중"));
        assert_eq!(
            refused(503, "something_new"),
            "다시 시작하지 못했어요. 서버가 503번 오류로 답했어요."
        );
        assert_eq!(
            format_host_resume_error(&DeskError::Transport("reset".into())),
            HOST_RESUME_NO_ANSWER
        );
    }

    #[test]
    fn a_restart_answer_from_the_previous_server_never_reaches_the_next_one() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), ui_tx);
        let accepted = || {
            BackendMsg::HostResumeResult(Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            }))
        };
        let (_, old_tx) = backend.scoped_client();
        assert!(old_tx.try_send(accepted()).is_ok());
        backend.resume_host();

        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9", "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let current = backend.connection_generation();
        let waiting: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(waiting.len(), 2);
        assert!(
            waiting
                .into_iter()
                .all(|msg| msg.for_connection(current).is_none())
        );
        assert!(old_tx.try_send(accepted()).is_ok());
        assert!(rx.try_recv().is_err());

        backend.resume_host();
        let answer = runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), rx.recv()).await })
            .expect("an answer about the current server")
            .expect("open channel");
        assert!(matches!(
            answer.for_connection(current),
            Some(BackendMsg::HostResumeResult(Err(_)))
        ));
    }

    #[test]
    fn bot_reads_held_across_a_connection_switch_are_dropped_before_reaching_the_ui() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (ui_tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), ui_tx);
        let (_, old_tx) = backend.scoped_client();
        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9", "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
        let now = Instant::now();
        let late_reads = vec![
            BackendMsg::BotModelPreferencesLoaded {
                prefs: Vec::new(),
                requested_at: now,
            },
            BackendMsg::BotInstructionsSnapshotsLoaded {
                snapshots: Vec::new(),
                requested_at: now,
            },
            BackendMsg::BotBrowserCapabilities {
                bot_id: "bot-1".to_string(),
                capabilities: Vec::new(),
            },
            BackendMsg::McpPreviewLoaded {
                project_id: None,
                bot_id: Some("bot-1".to_string()),
                servers: Vec::new(),
            },
        ];
        for msg in late_reads.into_iter().chain(bot_and_room_results()) {
            assert!(old_tx.try_send(msg).is_ok());
        }
        runtime.block_on(async { old_tx.send(BackendMsg::BotsBusy(false)).await.unwrap() });
        assert!(rx.try_recv().is_err());

        assert!(
            old_tx
                .try_send(bot_prompt_result(
                    BotPromptReply::Ticket(7),
                    Err("changed".to_string()),
                ))
                .is_ok()
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(BackendMsg::BotPromptFinished {
                request: 7,
                result: Err(_)
            })
        ));

        let (_, fresh_tx) = backend.scoped_client();
        assert!(
            fresh_tx
                .try_send(BackendMsg::BotBrowserCapabilities {
                    bot_id: "bot-1".to_string(),
                    capabilities: Vec::new(),
                })
                .is_ok()
        );
        let current = backend.connection_generation();
        assert!(matches!(
            rx.try_recv()
                .ok()
                .and_then(|msg| msg.for_connection(current)),
            Some(BackendMsg::BotBrowserCapabilities { .. })
        ));
    }

    fn backend_msg_name(msg: &BackendMsg) -> &'static str {
        match msg {
            BackendMsg::BotDeleted { .. } => "BotDeleted",
            BackendMsg::BotsActionResult(_) => "BotsActionResult",
            BackendMsg::BotModelPatchFailed { .. } => "BotModelPatchFailed",
            BackendMsg::RoomCreated(_) => "RoomCreated",
            BackendMsg::BotImportCommitted(_) => "BotImportCommitted",
            BackendMsg::RoutineSaved(_) => "RoutineSaved",
            BackendMsg::WorkflowSaved(_) => "WorkflowSaved",
            BackendMsg::BotPromptResult(_) => "BotPromptResult",
            _ => "other",
        }
    }

    #[test]
    fn inbox_spec_approval_question_and_bot_approval_send_preview_deny_hit_expected_endpoints() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);

        let base_url = runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let req_log = Arc::clone(&req_log);
                    tokio::spawn(async move {
                        let mut raw_bytes = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end: Option<usize> = None;
                        let mut content_length: usize = 0;
                        loop {
                            let n = stream.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            raw_bytes.extend_from_slice(&chunk[..n]);
                            if header_end.is_none()
                                && let Some(pos) =
                                    raw_bytes.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let headers = String::from_utf8_lossy(&raw_bytes[..pos]);
                                for line in headers.lines() {
                                    if let Some((name, value)) = line.split_once(':')
                                        && name.trim().eq_ignore_ascii_case("content-length")
                                    {
                                        content_length = value.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && raw_bytes.len() >= end + content_length
                            {
                                break;
                            }
                        }
                        let raw = String::from_utf8_lossy(&raw_bytes).into_owned();
                        let first_line = raw.lines().next().unwrap_or("").to_string();
                        let body = header_end
                            .map(|end| {
                                let slice_end = (end + content_length).min(raw_bytes.len());
                                String::from_utf8_lossy(&raw_bytes[end..slice_end]).into_owned()
                            })
                            .unwrap_or_default();
                        req_log
                            .lock()
                            .expect("log")
                            .push((first_line.clone(), body.clone()));
                        let (status, payload) = if first_line
                            .starts_with("POST /api/projects/proj-1/factory/items/item-7/spec ")
                        {
                            ("200 OK", r#"{"id":"item-7","stage":"queued"}"#)
                        } else if first_line
                            .starts_with("POST /api/inbox/factory:proj-1:item-7/resolve ")
                        {
                            (
                                "200 OK",
                                r#"{"id":"factory:proj-1:item-7","kind":"spec_approval","status":"resolved","title":"명세 승인"}"#,
                            )
                        } else if first_line.starts_with("POST /api/sessions/sess-9/respond ") {
                            ("200 OK", r#"{"ok":true,"inboxId":"inb-q9","status":"resolved"}"#)
                        } else if first_line.starts_with("POST /api/bots/tickets/issue ") {
                            ("200 OK", r#"{"ticket":{"ticketId":"tk-apr-retry"}}"#)
                        } else if first_line.starts_with("POST /api/bots/tickets/dispatch ")
                            && body.contains("tk-apr-retry")
                        {
                            (
                                "409 Conflict",
                                r#"{"error":{"code":"approval_state","message":"approval apr-retry is already approved"}}"#,
                            )
                        } else if first_line
                            .starts_with("POST /api/connectors/slack-1/send-execute ")
                        {
                            (
                                "200 OK",
                                r#"{"executed":true,"receipt":{"connectorId":"slack-1"}}"#,
                            )
                        } else if first_line.starts_with("POST /api/bots/bot-1/approvals/apr-deny/deny ") {
                            (
                                "200 OK",
                                r#"{"approval":{"approvalId":"apr-deny","status":"denied"},"denied":true}"#,
                            )
                        } else if first_line.starts_with("POST /api/bots/tickets/dispatch ") {
                            ("200 OK", r#"{"ok":true,"dispatched":true}"#)
                        } else if first_line.starts_with("GET /api/bots/approvals") {
                            ("200 OK", r#"{"approvals":[],"cards":[]}"#)
                        } else if first_line.starts_with("GET /api/bots/bot-1") {
                            ("200 OK", r#"{"bot":{"botId":"bot-1","slug":"b1","displayName":"봇"}}"#)
                        } else if first_line.starts_with("GET /api/snapshot ") {
                            (
                                "200 OK",
                                r#"{"seq":1,"serverVersion":"1","generatedAt":"2026-12-07T00:00:00Z","settings":{},"projects":[],"sessions":[],"inbox":[],"runner":{"state":"connected"}}"#,
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"ok":true}"#,
                            )
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            format!("http://127.0.0.1:{}", addr.port())
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);
        let client = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

        let spec_item = InboxItemView {
            id: "factory:proj-1:item-7".to_string(),
            kind: "spec_approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "명세 승인".to_string(),
            body: String::new(),
            project_id: Some("proj-1".to_string()),
            session_id: None,
            request_id: None,
            is_factory_paused: false,
        };
        backend.decide_inbox(spec_item.clone(), true);
        backend.decide_inbox(spec_item.clone(), false);
        let mut saw_spec_redirect = false;

        let question_item = InboxItemView {
            id: "inb-q9".to_string(),
            kind: "question".to_string(),
            status: "open".to_string(),
            priority: "normal".to_string(),
            title: "진행할까요?".to_string(),
            body: String::new(),
            project_id: Some("proj-1".to_string()),
            session_id: Some("sess-9".to_string()),
            request_id: Some("req-9".to_string()),
            is_factory_paused: false,
        };
        backend.decide_inbox(question_item.clone(), true);

        let preview_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "apr-retry",
            "approvalId": "apr-retry",
            "kind": "send_preview",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run-1",
            "descriptor": {
                "tool": "connector_send",
                "actionClass": "send",
                "target": "#general"
            },
            "payloadSha256": "d".repeat(64),
            "policyEpoch": 2,
            "source": "bot_approval",
            "sendPreview": {
                "connectorId": "slack-1",
                "kind": "slack",
                "accountLabel": "team-bot",
                "recipientsOrTarget": ["#general"],
                "bodyPreview": "hello team",
                "payloadSha256": "d".repeat(64)
            }
        }))
        .expect("preview card");
        backend.decide_bot_approval_card(preview_card, true);

        let deny_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "apr-deny",
            "approvalId": "apr-deny",
            "kind": "approval",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run-2",
            "payloadSha256": "e".repeat(64),
            "policyEpoch": 2,
            "source": "bot_approval"
        }))
        .expect("deny card");
        backend.decide_bot_approval_card(deny_card, false);

        let question_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "needs_you:run-q",
            "approvalId": "needs_you:run-q",
            "kind": "question",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run-q",
            "questionOptions": ["오전 9시", "오후 2시"],
            "payloadSha256": "f".repeat(64),
            "policyEpoch": 2,
            "source": "needs_you_run"
        }))
        .expect("question card");
        backend.answer_bot_approval_card(question_card, "오후 2시".to_string());

        let mut inbox_ok = 0usize;
        let mut bot_ok = 0usize;
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline && (inbox_ok < 2 || bot_ok < 3) {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg.for_connection(backend.connection_generation()) {
                        Some(BackendMsg::InboxActionResult { item_id, result })
                            if item_id == spec_item.id || item_id == question_item.id =>
                        {
                            result.expect("inbox action succeeds");
                            inbox_ok += 1;
                        }
                        Some(BackendMsg::OpenFactorySpecChanges {
                            project_id,
                            item_id,
                        }) => {
                            assert_eq!(project_id, "proj-1");
                            assert_eq!(item_id, "item-7");
                            saw_spec_redirect = true;
                        }
                        Some(BackendMsg::BotsActionResult(res)) => {
                            res.expect("bot action succeeds");
                            bot_ok += 1;
                        }
                        _ => {}
                    }
                }
            }
        });
        assert_eq!(inbox_ok, 2);
        assert_eq!(bot_ok, 3);
        assert!(
            saw_spec_redirect,
            "denying factory spec_approval from inbox must redirect to feedback editor"
        );

        let recorded = requests.lock().expect("recorded").clone();
        assert!(recorded.iter().any(|(req, body)| {
            req.starts_with("POST /api/projects/proj-1/factory/items/item-7/spec ")
                && body.contains("\"decision\":\"approve\"")
        }));
        assert!(!recorded.iter().any(|(req, body)| {
            req.starts_with("POST /api/projects/proj-1/factory/items/item-7/spec ")
                && body.contains("changes_requested")
        }));
        assert!(
            recorded
                .iter()
                .any(|(req, _)| req.starts_with("POST /api/inbox/factory:proj-1:item-7/resolve "))
        );
        assert!(recorded.iter().any(|(req, body)| {
            req.starts_with("POST /api/sessions/sess-9/respond ")
                && body.contains("\"kind\":\"answer\"")
                && body.contains("\"requestId\":\"req-9\"")
        }));
        assert!(
            recorded
                .iter()
                .any(|(req, _)| { req.starts_with("POST /api/bots/tickets/issue ") })
        );
        assert!(
            recorded
                .iter()
                .any(|(req, _)| { req.starts_with("POST /api/connectors/slack-1/send-execute ") })
        );
        assert!(
            recorded.iter().any(|(req, _)| {
                req.starts_with("POST /api/bots/bot-1/approvals/apr-deny/deny ")
            })
        );
        assert!(recorded.iter().any(|(req, body)| {
            req.starts_with("POST /api/bots/tickets/dispatch ") && body.contains("오후 2시")
        }));
    }

    #[test]
    fn skill_script_approval_sends_once_and_zero_when_read_only_for_unseen_provider() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let payload_sha = "c".repeat(64);
        let tree_sha = "a".repeat(64);
        let file_sha = "b".repeat(64);

        let base_url = runtime.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let req_log = Arc::clone(&req_log);
                    tokio::spawn(async move {
                        let mut raw_bytes = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end = None;
                        let mut content_length = 0usize;
                        loop {
                            let Ok(n) = stream.read(&mut chunk).await else {
                                return;
                            };
                            if n == 0 {
                                break;
                            }
                            raw_bytes.extend_from_slice(&chunk[..n]);
                            if header_end.is_none()
                                && let Some(pos) =
                                    raw_bytes.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                let end = pos + 4;
                                header_end = Some(end);
                                let headers = String::from_utf8_lossy(&raw_bytes[..end]);
                                for line in headers.lines() {
                                    if let Some((k, v)) = line.split_once(':')
                                        && k.trim().eq_ignore_ascii_case("content-length")
                                    {
                                        content_length = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && raw_bytes.len() >= end + content_length
                            {
                                break;
                            }
                        }
                        let raw = String::from_utf8_lossy(&raw_bytes).into_owned();
                        let first_line = raw.lines().next().unwrap_or("").to_string();
                        let body = header_end
                            .map(|end| {
                                let slice_end = (end + content_length).min(raw_bytes.len());
                                String::from_utf8_lossy(&raw_bytes[end..slice_end]).into_owned()
                            })
                            .unwrap_or_default();
                        req_log
                            .lock()
                            .expect("log")
                            .push((first_line.clone(), body.clone()));
                        let (status, payload): (&str, &str) = if first_line.starts_with(
                            "POST /api/bots/bot-unseen/approvals/apr-script-1/execute ",
                        ) {
                            (
                                "200 OK",
                                r#"{"ok":true,"approvalId":"apr-script-1","status":"approved"}"#,
                            )
                        } else if first_line.starts_with("POST /api/bots/tickets/issue ") {
                            ("200 OK", r#"{"ticket":{"ticketId":"tk-script-deny"}}"#)
                        } else if first_line.starts_with("POST /api/bots/tickets/dispatch ") {
                            ("200 OK", r#"{"ok":true,"status":"denied"}"#)
                        } else if first_line
                            .starts_with("POST /api/bots/bot-unseen/approvals/apr-owner-only/execute ")
                        {
                            (
                                "403 Forbidden",
                                r#"{"error":{"code":"forbidden","message":"Local owner only."}}"#,
                            )
                        } else if first_line
                            .starts_with("POST /api/bots/bot-unseen/approvals/apr-ro-1/execute ")
                        {
                            (
                                "403 Forbidden",
                                r#"{"error":{"code":"forbidden","message":"Read-only mobile session cannot decide approvals"}}"#,
                            )
                        } else if first_line.starts_with("GET /api/bots/approvals") {
                            ("200 OK", r#"{"approvals":[],"cards":[]}"#)
                        } else if first_line.starts_with("GET /api/bots/bot-unseen ") {
                            (
                                "200 OK",
                                r#"{"bot":{"botId":"bot-unseen","slug":"unseen","displayName":"Unseen Bot"}}"#,
                            )
                        } else if first_line.starts_with("GET /api/snapshot ") {
                            (
                                "200 OK",
                                r#"{"seq":1,"serverVersion":"1","generatedAt":"2026-12-25T00:00:00Z","settings":{},"projects":[],"sessions":[],"inbox":[],"runner":{"state":"connected"}}"#,
                            )
                        } else {
                            ("200 OK", r#"{"ok":true}"#)
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            format!("http://127.0.0.1:{}", addr.port())
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);
        let client = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

        let make_card = |id: &str| -> BotApprovalCard {
            serde_json::from_value(serde_json::json!({
                "cardId": format!("apr:{id}"),
                "approvalId": id,
                "kind": "approval",
                "botId": "bot-unseen",
                "botName": "Unseen Provider Bot",
                "runId": "run-1",
                "actionId": "skill_script:sk-script",
                "actionClass": "write_scoped",
                "descriptor": {
                    "tool": "skill_script",
                    "actionClass": "write_scoped",
                    "target": "Script Skill"
                },
                "payloadSha256": payload_sha,
                "policyEpoch": 2,
                "expiresAt": "2026-12-25T08:00:00.000Z",
                "source": "bot_approval",
                "skillScript": {
                    "skillId": "sk-script",
                    "skillName": "Script Skill",
                    "treeSha256": tree_sha,
                    "files": [
                        { "relPath": "scripts/run.sh", "sha256": file_sha, "bytes": 7 }
                    ],
                    "keptUntil": "content_or_policy_change"
                }
            }))
            .expect("script approval card")
        };

        let approve_card = make_card("apr-script-1");
        backend.decide_bot_approval_card(approve_card.clone(), true);
        backend.decide_bot_approval_card(approve_card, true);
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                    && let Some(BackendMsg::BotsActionResult(res)) =
                        msg.for_connection(backend.connection_generation())
                {
                    res.expect("approve succeeds");
                    return;
                }
            }
            panic!("missing approve result");
        });

        let deny_card = make_card("apr-script-deny");
        backend.decide_bot_approval_card(deny_card.clone(), false);
        backend.decide_bot_approval_card(deny_card, false);
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                    && let Some(BackendMsg::BotsActionResult(res)) =
                        msg.for_connection(backend.connection_generation())
                {
                    res.expect("deny succeeds");
                    return;
                }
            }
            panic!("missing deny result");
        });

        let owner_only_card = make_card("apr-owner-only");
        backend.decide_bot_approval_card(owner_only_card, true);
        let (mut saw_owner_readonly, mut saw_owner_err) = (false, false);
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline && !saw_owner_err {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg.for_connection(backend.connection_generation()) {
                        Some(BackendMsg::BotSendReadOnly) => saw_owner_readonly = true,
                        Some(BackendMsg::BotsActionResult(Err(_))) => saw_owner_err = true,
                        _ => {}
                    }
                }
            }
        });
        assert!(!saw_owner_readonly);
        assert!(saw_owner_err);

        let ro_card = make_card("apr-ro-1");
        backend.decide_bot_approval_card(ro_card, true);
        let (mut saw_readonly, mut saw_err) = (false, false);
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline && !(saw_readonly && saw_err) {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg.for_connection(backend.connection_generation()) {
                        Some(BackendMsg::BotSendReadOnly) => saw_readonly = true,
                        Some(BackendMsg::BotsActionResult(Err(_))) => saw_err = true,
                        _ => {}
                    }
                }
            }
        });
        assert!(saw_readonly);
        assert!(saw_err);

        let before_locked = requests.lock().expect("recorded").len();
        let locked_card = make_card("apr-ro-2");
        backend.decide_bot_approval_card(locked_card.clone(), true);
        backend.decide_bot_approval_card(locked_card, false);
        let mut locked_errs = 0usize;
        let mut locked_ro = 0usize;
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline && (locked_errs < 2 || locked_ro < 2) {
                if let Ok(Ok(msg)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    match msg.for_connection(backend.connection_generation()) {
                        Some(BackendMsg::BotSendReadOnly) => locked_ro += 1,
                        Some(BackendMsg::BotsActionResult(Err(_))) => locked_errs += 1,
                        _ => {}
                    }
                }
            }
        });
        assert_eq!(locked_ro, 2);
        assert_eq!(locked_errs, 2);

        let recorded = requests.lock().expect("recorded").clone();
        assert_eq!(recorded.len(), before_locked);
        assert_eq!(
            recorded
                .iter()
                .filter(|(req, _)| {
                    req.starts_with("POST /api/bots/bot-unseen/approvals/apr-script-1/execute ")
                })
                .count(),
            1
        );
        assert_eq!(
            recorded
                .iter()
                .filter(|(req, _)| req.starts_with("POST /api/bots/tickets/issue "))
                .count(),
            1
        );
        assert_eq!(
            recorded
                .iter()
                .filter(|(req, _)| req.starts_with("POST /api/bots/tickets/dispatch "))
                .count(),
            1
        );
        assert!(
            recorded
                .iter()
                .all(|(req, _)| !req.contains("/skills/activate"))
        );

        let err_with_code = |code: &str| DeskError::HttpStatus {
            status: 409,
            message: serde_json::json!({ "error": { "code": code, "message": code } }).to_string(),
        };
        assert_eq!(
            format_skill_script_error_ko(&err_with_code("approval_not_pending")),
            "이미 처리된 승인 요청이에요."
        );
        assert_eq!(
            format_skill_script_error_ko(&err_with_code("approval_expired")),
            "승인 요청 시간이 지났어요. 다시 실행해 주세요."
        );
    }

    #[test]
    fn stale_skill_script_read_only_error_does_not_lock_new_connection() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&runtime), tx);
        let (_, old_tx) = backend.scoped_client();
        let old_gen = old_tx.connection();
        let new_gen = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let locked = old_tx
            .run_if_current(|| {
                if let Ok(mut slot) = backend.read_only_script_conn_gen.lock() {
                    *slot = Some(old_gen);
                }
            })
            .is_some();
        assert!(!locked);
        assert_ne!(
            *backend.read_only_script_conn_gen.lock().expect("ro slot"),
            Some(old_gen)
        );
        assert_ne!(
            *backend.read_only_script_conn_gen.lock().expect("ro slot"),
            Some(new_gen)
        );
    }

    #[test]
    fn a_todo_list_shows_the_same_for_every_provider() {
        let reply = || {
            make_record(
                "t1",
                1,
                serde_json::from_value(serde_json::json!({
                    "kind": "assistant_message",
                    "id": "m1",
                    "text": "답변",
                    "status": "completed"
                }))
                .expect("assistant message"),
            )
        };
        let todo = || {
            make_record(
                "t1",
                2,
                serde_json::from_value(serde_json::json!({
                    "kind": "todo_list",
                    "id": "todo-1",
                    "status": "in_progress",
                    "todos": [
                        { "text": "읽기", "status": "completed" },
                        { "text": "고치기", "status": "in_progress" }
                    ]
                }))
                .expect("todo list"),
            )
        };
        let lists_for = |provider: &str, items: Vec<ItemRecord>| {
            let mut session = sample_session();
            session.provider = provider.to_string();
            build_thread_items(&SessionSnapshot {
                seq: 1,
                session,
                project_archived: false,
                threads: vec![],
                turns: vec![],
                items,
                work_items: vec![],
                earlier_turns: 0,
                has_more_turns: None,
                focused: None,
            })
            .into_iter()
            .filter_map(|view| match view.role_kind {
                ThreadRoleKind::TodoList(list) => Some((view.badge, list)),
                _ => None,
            })
            .collect::<Vec<_>>()
        };

        for provider in ["claude", "codex", "agy", "local-llm-added-later"] {
            let shown = lists_for(provider, vec![reply(), todo()]);
            assert_eq!(shown.len(), 1, "{provider}");
            assert_eq!(shown[0].0, "할 일 1/2", "{provider}");
            assert_eq!(shown[0].1.entries.len(), 2, "{provider}");
            assert!(lists_for(provider, vec![reply()]).is_empty(), "{provider}");
        }
    }

    #[test]
    fn a_completion_check_shows_the_same_for_every_provider_and_deduplicates_by_chain_id() {
        let reply = || {
            make_record(
                "t1",
                1,
                serde_json::from_value(serde_json::json!({
                    "kind": "assistant_message",
                    "id": "m1",
                    "text": "답변",
                    "status": "completed"
                }))
                .expect("assistant message"),
            )
        };
        let running = || {
            make_record(
                "t1",
                2,
                serde_json::from_value(serde_json::json!({
                    "kind": "completion_check",
                    "id": "cc-1",
                    "chainId": "cc-1",
                    "state": "check_running",
                    "status": null,
                    "returnedCount": 0,
                    "maxReturns": 3,
                    "failures": [],
                    "autoTurnIds": []
                }))
                .expect("running check"),
            )
        };
        let failed = || {
            make_record(
                "t1",
                3,
                serde_json::from_value(serde_json::json!({
                    "kind": "completion_check",
                    "id": "cc-1",
                    "chainId": "cc-1",
                    "state": "reported",
                    "status": "failed",
                    "reason": "limit_reached",
                    "returnedCount": 3,
                    "maxReturns": 3,
                    "failures": [{ "index": 0, "command": "cargo test", "exitCode": 101 }],
                    "autoTurnIds": ["t-2", "t-3", "t-4"]
                }))
                .expect("failed check"),
            )
        };
        let checks_for = |provider: &str, items: Vec<ItemRecord>| {
            let mut session = sample_session();
            session.provider = provider.to_string();
            build_thread_items(&SessionSnapshot {
                seq: 1,
                session,
                project_archived: false,
                threads: vec![],
                turns: vec![],
                items,
                work_items: vec![],
                earlier_turns: 0,
                has_more_turns: None,
                focused: None,
            })
            .into_iter()
            .filter_map(|view| match view.role_kind {
                ThreadRoleKind::CompletionCheck(check) => Some((view.badge, check)),
                _ => None,
            })
            .collect::<Vec<_>>()
        };

        for provider in ["claude", "codex", "agy", "local-llm-added-later"] {
            let shown = checks_for(provider, vec![reply(), running(), failed()]);
            assert_eq!(shown.len(), 1, "{provider}");
            assert_eq!(shown[0].0, "검사 실패", "{provider}");
            assert_eq!(shown[0].1.chain_id, "cc-1", "{provider}");
            assert_eq!(shown[0].1.returned_count, 3, "{provider}");
            assert_eq!(shown[0].1.failures.len(), 1, "{provider}");
            assert!(checks_for(provider, vec![reply()]).is_empty(), "{provider}");
        }
    }

    #[test]
    fn malformed_completion_check_never_falls_through_to_other_item() {
        let malformed = make_record(
            "t1",
            2,
            serde_json::from_value(serde_json::json!({
                "kind": "completion_check",
                "summary": "should stay gated",
                "message": "should not leak",
                "text": "should return none"
            }))
            .expect("malformed completion_check"),
        );
        let mut dated_user_days = HashSet::new();
        assert!(item_to_view(&malformed, None, &mut dated_user_days).is_none());

        let shown = build_thread_items(&SessionSnapshot {
            seq: 1,
            session: sample_session(),
            project_archived: false,
            threads: vec![],
            turns: vec![],
            items: vec![malformed],
            work_items: vec![],
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        });
        assert!(shown.is_empty());
    }

    #[test]
    fn item_to_view_formats_codex_tool_calls_todo_list_plan_and_reasoning() {
        let mut days = HashSet::new();
        let mk_record = |item: Item| ItemRecord {
            session_id: "s1".to_string(),
            thread_id: "th1".to_string(),
            turn_id: "t1".to_string(),
            position: 0,
            created_at: "2026-12-08T01:00:00Z".to_string(),
            updated_at: "2026-12-08T01:00:00Z".to_string(),
            item,
        };

        let todo = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "todo-1",
                "kind": "todo_list",
                "status": "in_progress",
                "todos": [
                    { "text": "Inspect providers", "status": "completed" },
                    { "text": "Wire WorkingCard", "status": "in_progress" }
                ]
            }))),
            None,
            &mut days,
        )
        .expect("todo_list view");
        assert_eq!(todo.badge, "할 일 1/2");
        assert_eq!(
            todo.body,
            "- Inspect providers (완료)\n- Wire WorkingCard (진행 중)"
        );
        let ThreadRoleKind::TodoList(list) = &todo.role_kind else {
            panic!("todo_list must render as a list, got {:?}", todo.role_kind);
        };
        assert_eq!(list.entries.len(), 2);

        let plan = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "plan-1",
                "type": "plan",
                "steps": [{ "text": "Parse CodexJsonl" }, { "text": "Update GPUI" }]
            }))),
            None,
            &mut days,
        )
        .expect("plan view");
        assert_eq!(plan.badge, "계획");
        assert_eq!(plan.body, "Parse CodexJsonl · Update GPUI");

        let reasoning = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "reason-1",
                "type": "reasoning",
                "summary": "Comparing Codex item schemas"
            }))),
            None,
            &mut days,
        )
        .expect("reasoning view");
        assert_eq!(reasoning.badge, "생각");
        assert_eq!(reasoning.body, "Comparing Codex item schemas");

        let file_change = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "fc-1".to_string(),
                status: ItemStatus::Completed,
                tool_name: "file_change".to_string(),
                tool_kind: ToolKind::Unknown,
                title: None,
                input: None,
                output: None,
                error: None,
                duration_ms: Some(120),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: Some(vec![
                    serde_json::json!({ "path": "src/drivers.rs", "kind": "update" }),
                    serde_json::json!({ "path": "src/thread_pane.rs", "kind": "update" }),
                ]),
            }))),
            None,
            &mut days,
        )
        .expect("file_change tool view");
        assert_eq!(file_change.badge, "파일 변경");
        assert_eq!(file_change.body, "src/drivers.rs 외 1개 파일");
        assert_eq!(file_change.meta.as_deref(), Some("120ms"));

        let mcp = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "mcp-1".to_string(),
                status: ItemStatus::InProgress,
                tool_name: "mcp_tool_call".to_string(),
                tool_kind: ToolKind::Unknown,
                title: None,
                input: None,
                output: None,
                error: None,
                duration_ms: None,
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: Some("docs".to_string()),
                tool: Some("search_docs".to_string()),
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("mcp tool view");
        assert_eq!(mcp.badge, "search_docs");
        assert_eq!(mcp.body, "docs/search_docs");
        assert_eq!(mcp.meta.as_deref(), Some("실행 중"));
    }

    #[test]
    fn bounded_reconnect_backoff_doubles_to_60s_cap_and_resets_cleanly() {
        let mut backoff = BoundedReconnectBackoff::default();
        let observed: Vec<Duration> = (0..8).map(|_| backoff.next_delay()).collect();
        assert_eq!(
            observed,
            vec![
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
                Duration::from_secs(16),
                Duration::from_secs(32),
                Duration::from_secs(60),
                Duration::from_secs(60),
            ]
        );
        assert_eq!(backoff.attempt(), 8);

        backoff.reset();
        assert_eq!(backoff.attempt(), 0);
        assert_eq!(backoff.next_delay(), Duration::from_secs(1));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn managed_server_crash_restart_applies_backoff_manual_reset_and_shutdown_cancel() {
        use std::process::{Command, Stdio};

        let spawn_exit_server = || {
            let child = Command::new("sh")
                .args(["-c", "exit 1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn sh exit");
            crate::server_host::ManagedDeskServer::from_child_for_test(child)
        };

        let managed_slot = Arc::new(Mutex::new(Some(spawn_exit_server())));
        let client_slot = Arc::new(Mutex::new(None));
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = Arc::new(AtomicU64::new(0));
        let supervisor_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (manual_reset_tx, reset_rx) = watch::channel(0u64);

        let attempts = Arc::new(AtomicU64::new(0));
        let attempts_cb = attempts.clone();
        let restart_timestamps = Arc::new(Mutex::new(Vec::<Instant>::new()));
        let ts_cb = restart_timestamps.clone();

        let (hold_gate_tx, hold_gate_rx) = watch::channel(false);
        let ctx = ManagedSupervisorContext {
            managed_slot: managed_slot.clone(),
            client_slot,
            connection_mode_slot: Arc::new(Mutex::new(None)),
            host_pool: Arc::new(Mutex::new(MultiHostPool::new())),
            rt_slot,
            rt_gen,
            supervisor_gen,
            expected_sup_gen: 1,
            tx,
            shutdown_rx,
            reset_rx,
            policy: CrashRestartPolicy {
                initial_backoff: Duration::from_millis(25),
                max_backoff: Duration::from_millis(120),
                poll_interval: Duration::from_millis(5),
                reset_after_uptime: Duration::from_secs(30),
            },
            mcp_preview_cache: Arc::new(Mutex::new(McpPreviewCache::default())),
        };

        let sup_task = tokio::spawn(async move {
            let gate = hold_gate_rx;
            supervise_managed_server_with_restart(ctx, move || {
                let idx = attempts_cb.fetch_add(1, Ordering::SeqCst) + 1;
                ts_cb.lock().unwrap().push(Instant::now());
                let mut gate = gate.clone();
                async move {
                    if idx >= 3 {
                        let _ = gate.wait_for(|v| *v).await;
                    }
                    if idx <= 2 {
                        let client = DeskClient::new(
                            DeskConfig::new("http://127.0.0.1:1", "t".repeat(32)).unwrap(),
                        )
                        .unwrap();
                        let child = Command::new("sh")
                            .args(["-c", if idx == 2 { "sleep 5" } else { "exit 1" }])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn()
                            .expect("spawn sh child");
                        Ok(Some(RestartedManagedDesk {
                            client,
                            auto_discovered: true,
                            managed_server: Some(
                                crate::server_host::ManagedDeskServer::from_child_for_test(child),
                            ),
                            connection_mode: ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            initial_host_mode: None,
                        }))
                    } else {
                        Err(anyhow::anyhow!("still down"))
                    }
                }
            })
            .await;
        });

        let msg1 = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("disconnect msg")
            .unwrap();
        assert!(matches!(
            msg1,
            BackendMsg::RealtimeConnectionChanged(ConnectionState::Disconnected)
        ));

        let ready1 = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("first restart ready")
            .unwrap();
        assert!(matches!(ready1, BackendMsg::ServerReady { .. }));

        let msg2 = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("second disconnect msg")
            .unwrap();
        assert!(matches!(
            msg2,
            BackendMsg::RealtimeConnectionChanged(ConnectionState::Disconnected)
        ));

        let ready2 = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("second restart ready")
            .unwrap();
        assert!(matches!(ready2, BackendMsg::ServerReady { .. }));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);

        {
            let guard = restart_timestamps.lock().unwrap();
            assert_eq!(guard.len(), 2);
            assert!(guard[1].duration_since(guard[0]) >= Duration::from_millis(40));
        }

        manual_reset_tx.send_modify(|v| *v += 1);
        let _ = hold_gate_tx.send(true);
        if let Some(mut running) = managed_slot.lock().unwrap().take() {
            running.shutdown();
        }
        let _ = shutdown_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), sup_task)
            .await
            .expect("supervisor cancels cleanly on shutdown")
            .expect("supervisor join");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn managed_server_stops_restarting_only_when_the_database_is_refused() {
        use std::process::{Command, Stdio};

        let child = Command::new("sh")
            .args(["-c", "exit 1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sh exit");
        let (tx, rx) = async_channel::unbounded();
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let (_reset_tx, reset_rx) = watch::channel(0u64);
        let ctx = ManagedSupervisorContext {
            managed_slot: Arc::new(Mutex::new(Some(
                crate::server_host::ManagedDeskServer::from_child_for_test(child),
            ))),
            client_slot: Arc::new(Mutex::new(None)),
            connection_mode_slot: Arc::new(Mutex::new(None)),
            host_pool: Arc::new(Mutex::new(MultiHostPool::new())),
            rt_slot: Arc::new(Mutex::new(None)),
            rt_gen: Arc::new(AtomicU64::new(0)),
            supervisor_gen: Arc::new(AtomicU64::new(1)),
            expected_sup_gen: 1,
            tx,
            shutdown_rx,
            reset_rx,
            policy: CrashRestartPolicy {
                initial_backoff: Duration::from_millis(5),
                max_backoff: Duration::from_millis(10),
                poll_interval: Duration::from_millis(5),
                reset_after_uptime: Duration::from_secs(30),
            },
            mcp_preview_cache: Arc::new(Mutex::new(McpPreviewCache::default())),
        };
        let attempts = Arc::new(AtomicU64::new(0));
        let attempts_cb = attempts.clone();
        tokio::time::timeout(
            Duration::from_secs(5),
            supervise_managed_server_with_restart(ctx, move || {
                let attempt = attempts_cb.fetch_add(1, Ordering::SeqCst) + 1;
                async move {
                    if attempt < 3 {
                        Err(anyhow::anyhow!("still down"))
                    } else {
                        Err(UnknownDatabaseRefused::new("local Desk server".to_string()).into())
                    }
                }
            }),
        )
        .await
        .expect("a refused database must end the restart loop");
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        let mut failures = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let BackendMsg::ServerDiscoveryFailed(reason) = msg {
                failures.push(reason);
            }
        }
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("백업을 복원하세요"), "{}", failures[0]);
    }

    #[test]
    fn switching_remote_hosts_revokes_old_tunnel_and_tracks_active_tunnel_exit() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let (tx, _rx) = async_channel::unbounded();
        let controller = BackendController::new(Arc::clone(&runtime), tx);

        let gate_a = desk_protocol::SessionGate::open();
        let gate_b = desk_protocol::SessionGate::open();
        let client_a =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:4327", "t".repeat(32)).unwrap())
                .unwrap();
        let client_b =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:4328", "t".repeat(32)).unwrap())
                .unwrap();

        controller.connect_client_with_host_state(
            client_a,
            ConnectionMode::Remote {
                destination: "ops@host-a".to_string(),
                instance_id: "inst-a".to_string(),
                local_port: 4327,
            },
            Some(HostMode::Normal),
            Some(ManagedSshTunnel::from_gate_for_test(gate_a.clone())),
        );
        assert!(controller.has_live_remote_tunnel());
        assert!(!gate_a.is_revoked());

        controller.connect_client_with_host_state(
            client_b,
            ConnectionMode::Remote {
                destination: "ops@host-b".to_string(),
                instance_id: "inst-b".to_string(),
                local_port: 4328,
            },
            Some(HostMode::Normal),
            Some(ManagedSshTunnel::from_gate_for_test(gate_b.clone())),
        );
        for _ in 0..40 {
            if gate_a.is_revoked() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(gate_a.is_revoked());
        assert!(controller.has_live_remote_tunnel());

        gate_b.revoke();
        controller.reap_revoked_remote_tunnels(Some("tunnel B exited".to_string()));
        assert!(!controller.has_live_remote_tunnel());
        assert!(matches!(
            controller.prepare_host_dispatch(
                &HostId::remote("ops@host-b").unwrap(),
                HostCapabilityAction::InteractiveSession,
            ),
            Err(HostDispatchError::HostDisconnected {
                exit_code: Some(75),
                ..
            })
        ));
    }

    #[test]
    fn start_session_rejects_without_local_fallback_when_active_host_cleared() {
        let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let (tx, rx) = async_channel::unbounded();
        let controller = BackendController::new(Arc::clone(&runtime), tx);

        let local_client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:4317", "t".repeat(32)).unwrap())
                .unwrap();
        controller.register_pool_host(
            HostId::local(),
            local_client,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            Some(HostMode::Normal),
            None,
        );
        assert!(controller.active_host_id().is_none());

        controller.start_session(NewSessionSubmit {
            project_id: Some("proj-1".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: None,
            account_id: None,
            text: "must fail closed without active host".to_string(),
            attachments: Vec::new(),
            work_key: None,
            issue: None,
            autonomy: None,
        });

        let msg = rx.try_recv().expect("session error message");
        assert!(matches!(
            msg,
            BackendMsg::SessionStarted(Err(ref err)) if err.contains("Not connected")
        ));
    }

    #[tokio::test]
    async fn bot_computer_stream_reconnect_resets_on_manual_and_cancels_on_shutdown() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicU64::new(0));
        let hits_srv = hits.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let idx = hits_srv.fetch_add(1, Ordering::SeqCst) + 1;
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = socket.read(&mut buf).await;
                    let body = if idx <= 2 {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n"
                    };
                    let _ = socket.write_all(body.as_bytes()).await;
                    if idx > 2 {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                });
            }
        });

        let client = DeskClient::new(
            DeskConfig::new(format!("http://127.0.0.1:{port}"), "t".repeat(32)).unwrap(),
        )
        .unwrap();
        let generation = Arc::new(AtomicU64::new(1));
        let (tx, _rx) = async_channel::unbounded();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (manual_reset_tx, reset_rx) = watch::channel(0u64);

        let stream_task = tokio::spawn(run_bot_computer_stream_loop(BotComputerStreamLoop {
            client,
            stream_bot: "bot-1".to_string(),
            conn_gen: 1,
            generation,
            tx,
            initial_backoff: Duration::from_secs(5),
            max_backoff: Duration::from_secs(60),
            shutdown_rx,
            reset_rx,
        }));

        tokio::time::timeout(Duration::from_secs(2), async {
            while hits.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("first stream attempt");

        manual_reset_tx.send_modify(|v| *v += 1);
        tokio::time::timeout(Duration::from_secs(1), async {
            while hits.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("manual reset wakes 5s backoff immediately");

        let _ = shutdown_tx.send(true);
        tokio::time::timeout(Duration::from_secs(1), stream_task)
            .await
            .expect("shutdown cancels active backoff wait immediately")
            .expect("stream task join");
        server.abort();
    }

    #[test]
    fn backend_controller_host_status_seq_and_live_tunnel_check() {
        let rt = Arc::new(Runtime::new().unwrap());
        let (tx, _rx) = async_channel::unbounded();
        let controller = BackendController::new(rt, tx);
        assert!(!controller.has_live_remote_tunnel());
        let e0 = controller.host_status_epoch.load(Ordering::Acquire);
        let e1 = controller.bump_host_status_epoch();
        assert_eq!(e1, e0 + 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn managed_server_crash_backoff_wakes_immediately_on_manual_reset() {
        use std::process::{Command, Stdio};

        let spawn_exit_server = || {
            let child = Command::new("sh")
                .args(["-c", "exit 1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn sh exit");
            crate::server_host::ManagedDeskServer::from_child_for_test(child)
        };

        let managed_slot = Arc::new(Mutex::new(Some(spawn_exit_server())));
        let client_slot = Arc::new(Mutex::new(None));
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = Arc::new(AtomicU64::new(0));
        let supervisor_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (manual_reset_tx, reset_rx) = watch::channel(0u64);

        let ctx = ManagedSupervisorContext {
            managed_slot: managed_slot.clone(),
            client_slot,
            connection_mode_slot: Arc::new(Mutex::new(None)),
            host_pool: Arc::new(Mutex::new(MultiHostPool::new())),
            rt_slot,
            rt_gen,
            supervisor_gen,
            expected_sup_gen: 1,
            tx,
            shutdown_rx,
            reset_rx,
            policy: CrashRestartPolicy {
                initial_backoff: Duration::from_secs(10),
                max_backoff: Duration::from_secs(60),
                poll_interval: Duration::from_millis(5),
                reset_after_uptime: Duration::from_secs(60),
            },
            mcp_preview_cache: Arc::new(Mutex::new(McpPreviewCache::default())),
        };

        let sup_task = tokio::spawn(async move {
            supervise_managed_server_with_restart(ctx, move || async move {
                let client =
                    DeskClient::new(DeskConfig::new("http://127.0.0.1:1", "t".repeat(32)).unwrap())
                        .unwrap();
                let child = Command::new("sh")
                    .args(["-c", "sleep 5"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn sh child");
                Ok(Some(RestartedManagedDesk {
                    client,
                    auto_discovered: true,
                    managed_server: Some(
                        crate::server_host::ManagedDeskServer::from_child_for_test(child),
                    ),
                    connection_mode: ConnectionMode::Local {
                        is_standalone: true,
                        identity: None,
                    },
                    initial_host_mode: None,
                }))
            })
            .await;
        });

        let msg = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("disconnect msg")
            .unwrap();
        assert!(matches!(
            msg,
            BackendMsg::RealtimeConnectionChanged(ConnectionState::Disconnected)
        ));

        manual_reset_tx.send_modify(|v| *v += 1);
        let ready = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("manual reset cancels 10s backoff immediately")
            .unwrap();
        assert!(matches!(ready, BackendMsg::ServerReady { .. }));

        if let Some(mut running) = managed_slot.lock().unwrap().take() {
            running.shutdown();
        }
        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), sup_task).await;
    }

    #[test]
    fn format_tool_call_item_extracts_inline_error_summary_from_error_and_output() {
        let mk_record = |item: Item| ItemRecord {
            session_id: "s1".to_string(),
            thread_id: "th1".to_string(),
            turn_id: "t1".to_string(),
            position: 0,
            created_at: "2026-12-08T01:00:00Z".to_string(),
            updated_at: "2026-12-08T01:00:00Z".to_string(),
            item,
        };
        let mut days = HashSet::new();

        let with_error = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "err-1".to_string(),
                status: ItemStatus::Failed,
                tool_name: "mcp_tool_call".to_string(),
                tool_kind: ToolKind::Mcp,
                title: None,
                input: None,
                output: None,
                error: Some(desk_protocol::ServerErrorInfo {
                    code: Some("unauthorized".to_string()),
                    message: "Token expired\nplease re-login".to_string(),
                    retryable: None,
                    resets_at: None,
                }),
                duration_ms: Some(15),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: Some("docs".to_string()),
                tool: Some("fetch".to_string()),
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("tool view with error");
        assert_eq!(with_error.meta.as_deref(), Some("실패"));
        assert_eq!(
            with_error.error_summary.as_deref(),
            Some("unauthorized: Token expired")
        );

        let with_cmd_output = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "err-2".to_string(),
                status: ItemStatus::Failed,
                tool_name: "Bash".to_string(),
                tool_kind: ToolKind::Command,
                title: None,
                input: None,
                output: Some(ToolOutput {
                    text: "> app@1.0 test\nzsh:1: command not found: foobar\nexit 127".to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error: None,
                duration_ms: Some(42),
                command: Some("foobar".to_string()),
                cwd: None,
                exit_code: Some(127),
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("command failure view");
        assert_eq!(with_cmd_output.body, "foobar");
        assert_eq!(with_cmd_output.meta.as_deref(), Some("실패 (exit 127)"));
        assert_eq!(
            with_cmd_output.error_summary.as_deref(),
            Some("zsh:1: command not found: foobar")
        );

        let with_mcp_json = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "err-3".to_string(),
                status: ItemStatus::Failed,
                tool_name: "mcp_tool_call".to_string(),
                tool_kind: ToolKind::Mcp,
                title: Some("docs: search".to_string()),
                input: None,
                output: Some(ToolOutput {
                    text: r#"{"isError":true,"content":[{"type":"text","text":"Missing required parameter: id"}]}"#.to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error: None,
                duration_ms: None,
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: Some("docs".to_string()),
                tool: Some("search".to_string()),
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("mcp json error view");
        assert_eq!(
            with_mcp_json.error_summary.as_deref(),
            Some("Missing required parameter: id")
        );

        let tool_result_err = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-err",
                "type": "tool_result",
                "toolName": "Read",
                "isError": true,
                "output": "ENOENT: no such file or directory"
            }))),
            None,
            &mut days,
        )
        .expect("tool_result error view");
        assert_eq!(tool_result_err.meta.as_deref(), Some("실패"));
        assert_eq!(
            tool_result_err.error_summary.as_deref(),
            Some("ENOENT: no such file or directory")
        );

        let ok_cmd = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "ok-1".to_string(),
                status: ItemStatus::Completed,
                tool_name: "Bash".to_string(),
                tool_kind: ToolKind::Command,
                title: None,
                input: None,
                output: Some(ToolOutput {
                    text: "all passed".to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error: None,
                duration_ms: Some(12),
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
            }))),
            None,
            &mut days,
        )
        .expect("ok cmd view");
        assert_eq!(ok_cmd.error_summary, None);
    }

    #[test]
    fn summarize_output_text_explains_only_exact_redacted_marker() {
        for whole in [
            "[REDACTED sha256:0123456789ab]",
            "[REDACTED sha256:0123456789AB]",
            "  \n[REDACTED sha256:abcdef012345]\r\n ",
        ] {
            assert_eq!(
                summarize_output_text(whole).as_deref(),
                Some(REDACTED_OUTPUT_NOTICE)
            );
            assert_ne!(
                summarize_output_text(whole).as_deref(),
                Some("결과 수신 완료")
            );
            assert_eq!(
                summarize_error_output_text(whole).as_deref(),
                Some(REDACTED_OUTPUT_NOTICE)
            );
        }

        assert_eq!(
            summarize_output_text("before [REDACTED sha256:0123456789ab] after").as_deref(),
            Some("before [REDACTED sha256:0123456789ab] after")
        );
        assert_eq!(
            summarize_output_text("[REDACTED sha256:0123456789ab] after").as_deref(),
            Some("[REDACTED sha256:0123456789ab] after")
        );
        assert_eq!(
            summarize_output_text(r#"{"token":"[REDACTED sha256:0123456789ab]","message":"ok"}"#)
                .as_deref(),
            Some("ok")
        );
        assert_eq!(
            summarize_output_text("all passed").as_deref(),
            Some("all passed")
        );
        assert_eq!(
            summarize_error_output_text("error: permission denied").as_deref(),
            Some("error: permission denied")
        );
        assert_eq!(
            summarize_error_output_text("before [REDACTED sha256:0123456789ab] after").as_deref(),
            Some("before [REDACTED sha256:0123456789ab] after")
        );

        for not_whole_marker in [
            "[REDACTED sha256:0123456789a]",
            "[REDACTED sha256:0123456789abc]",
            "[REDACTED sha256:0123456789zz]",
            "[REDACTED]",
            "[REDACTED_INVALID_IMAGE]",
            "[REDACTED sha256:0123456789ab] [REDACTED sha256:abcdef012345]",
        ] {
            assert_eq!(
                summarize_output_text(not_whole_marker).as_deref(),
                Some("결과 수신 완료")
            );
            assert_eq!(summarize_error_output_text(not_whole_marker), None);
        }

        assert_eq!(summarize_output_text("   "), None);
        assert_eq!(summarize_error_output_text("   "), None);

        assert_eq!(
            summarize_output_text(r#"{"message":"[REDACTED sha256:0123456789ab]"}"#).as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );
        assert_eq!(
            summarize_output_text(
                r#"{"message":"{\"message\":\"[REDACTED sha256:0123456789ab]\"}"}"#
            )
            .as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );
        for malformed in [
            r#"{"message":"[REDACTED]"}"#,
            r#"{"message":"[REDACTED sha256:0123456789zz]"}"#,
            r#"{"message":"[REDACTED_INVALID_IMAGE]"}"#,
            r#"{"message":"{\"message\":\"[REDACTED]\"}"}"#,
        ] {
            assert_eq!(
                summarize_output_text(malformed).as_deref(),
                Some("결과 수신 완료")
            );
            assert_eq!(summarize_error_output_text(malformed), None);
        }
        assert_eq!(
            summarize_error_output_text(
                r#"{"error":"{\"message\":\"[REDACTED sha256:0123456789ab]\"}"}"#
            )
            .as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );
        assert_eq!(
            summarize_output_text(r#"{"tool":"[REDACTED sha256:0123456789ab]"}"#).as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );
        assert_eq!(
            summarize_output_text(r#"{"server":"vault","tool":"[REDACTED sha256:0123456789ab]"}"#)
                .as_deref(),
            Some("vault")
        );
        assert_eq!(
            summarize_output_text(r#"{"changes":[{"path":"[REDACTED sha256:0123456789ab]"}]}"#)
                .as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );
        assert_eq!(
            summarize_output_text(
                r#"{"changes":[{"path":"[REDACTED sha256:0123456789ab]"},{"path":"src/main.rs"}]}"#
            )
            .as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            summarize_output_text(r#"{"tool":"[REDACTED]"}"#).as_deref(),
            Some("결과 수신 완료")
        );
        assert_eq!(
            summarize_output_text(r#"{"changes":[{"path":"[REDACTED]"}]}"#).as_deref(),
            Some("결과 수신 완료")
        );
    }

    #[test]
    fn item_to_view_shows_redacted_output_notice_with_status_for_unknown_provider() {
        let mk_record = |item: Item| ItemRecord {
            session_id: "s1".to_string(),
            thread_id: "th1".to_string(),
            turn_id: "t1".to_string(),
            position: 0,
            created_at: "2026-12-08T01:00:00Z".to_string(),
            updated_at: "2026-12-08T01:00:00Z".to_string(),
            item,
        };
        let mk_tool = |id: &str,
                       status: ItemStatus,
                       tool_name: &str,
                       tool_kind: ToolKind,
                       command: Option<&str>,
                       error: Option<desk_protocol::ServerErrorInfo>,
                       duration_ms: Option<u64>,
                       exit_code: Option<i32>,
                       text: Option<&str>| {
            Item::ToolCall(Box::new(ToolCallItemFields {
                id: id.to_string(),
                status,
                tool_name: tool_name.to_string(),
                tool_kind,
                title: None,
                input: None,
                output: text.map(|t| ToolOutput {
                    text: t.to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error,
                duration_ms,
                command: command.map(str::to_string),
                cwd: None,
                exit_code,
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: None,
            }))
        };
        let mut days = HashSet::new();

        let completed = item_to_view(
            &mk_record(mk_tool(
                "redacted-ok",
                ItemStatus::Completed,
                "unknown-provider:mystery_tool",
                ToolKind::Unknown,
                None,
                None,
                Some(12),
                None,
                Some("  [REDACTED sha256:0123456789ab]\n"),
            )),
            None,
            &mut days,
        )
        .expect("completed redacted view");
        assert_eq!(completed.body, REDACTED_OUTPUT_NOTICE);
        assert_ne!(completed.body, "결과 수신 완료");
        assert_eq!(completed.meta.as_deref(), Some("12ms"));
        assert_eq!(completed.error_summary, None);

        let failed_exit = item_to_view(
            &mk_record(mk_tool(
                "redacted-fail-exit",
                ItemStatus::Failed,
                "unknown-provider:secret_dump",
                ToolKind::Other,
                None,
                None,
                Some(20),
                Some(1),
                Some("[REDACTED sha256:0123456789AB]"),
            )),
            None,
            &mut days,
        )
        .expect("failed exit redacted view");
        assert_eq!(failed_exit.body, REDACTED_OUTPUT_NOTICE);
        assert_ne!(failed_exit.body, "결과 수신 완료");
        assert_eq!(failed_exit.meta.as_deref(), Some("실패 (exit 1)"));
        assert_eq!(failed_exit.error_summary, None);

        let failed = item_to_view(
            &mk_record(mk_tool(
                "redacted-fail",
                ItemStatus::Failed,
                "unknown-provider:secret_dump",
                ToolKind::Other,
                None,
                None,
                None,
                None,
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("failed redacted view");
        assert_eq!(failed.body, REDACTED_OUTPUT_NOTICE);
        assert_eq!(failed.meta.as_deref(), Some("실패"));
        assert_eq!(failed.error_summary, None);

        let failed_cmd_with_redacted_output = item_to_view(
            &mk_record(mk_tool(
                "redacted-cmd-fail",
                ItemStatus::Failed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some("printenv"),
                None,
                None,
                Some(1),
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("failed command redacted output view");
        assert_eq!(
            failed_cmd_with_redacted_output.body,
            format!("printenv · {REDACTED_OUTPUT_NOTICE}")
        );
        assert_eq!(
            failed_cmd_with_redacted_output.meta.as_deref(),
            Some("실패 (exit 1)")
        );
        assert_eq!(failed_cmd_with_redacted_output.error_summary, None);

        let completed_cmd_with_redacted_output = item_to_view(
            &mk_record(mk_tool(
                "redacted-cmd-ok",
                ItemStatus::Completed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some("cat .env"),
                None,
                Some(12),
                Some(0),
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("completed command redacted output view");
        assert_eq!(
            completed_cmd_with_redacted_output.body,
            format!("cat .env · {REDACTED_OUTPUT_NOTICE}")
        );
        assert_eq!(
            completed_cmd_with_redacted_output.meta.as_deref(),
            Some("12ms")
        );
        assert_eq!(completed_cmd_with_redacted_output.error_summary, None);

        let completed_mcp_with_redacted_output = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "redacted-mcp-ok".to_string(),
                status: ItemStatus::Completed,
                tool_name: "mcp_tool_call".to_string(),
                tool_kind: ToolKind::Mcp,
                title: None,
                input: None,
                output: Some(ToolOutput {
                    text: "[REDACTED sha256:0123456789ab]".to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error: None,
                duration_ms: Some(8),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: Some("vault".to_string()),
                tool: Some("read".to_string()),
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("completed mcp redacted output view");
        assert_eq!(
            completed_mcp_with_redacted_output.body,
            format!("vault/read · {REDACTED_OUTPUT_NOTICE}")
        );
        assert_eq!(
            completed_mcp_with_redacted_output.meta.as_deref(),
            Some("8ms")
        );
        assert_eq!(completed_mcp_with_redacted_output.error_summary, None);

        let failed_cmd_with_coded_redacted_error = item_to_view(
            &mk_record(mk_tool(
                "redacted-cmd-err-code",
                ItemStatus::Failed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some("printenv"),
                Some(desk_protocol::ServerErrorInfo {
                    code: Some("E_SECRET".to_string()),
                    message: "[REDACTED sha256:0123456789ab]".to_string(),
                    retryable: None,
                    resets_at: None,
                }),
                None,
                Some(1),
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("failed command coded redacted error view");
        assert_eq!(
            failed_cmd_with_coded_redacted_error.body,
            format!("printenv · {REDACTED_OUTPUT_NOTICE}")
        );
        assert_eq!(
            failed_cmd_with_coded_redacted_error
                .error_summary
                .as_deref(),
            Some("E_SECRET")
        );

        let failed_no_cmd_with_coded_redacted_error = item_to_view(
            &mk_record(mk_tool(
                "redacted-nocmd-err-code",
                ItemStatus::Failed,
                "unknown-provider:shell",
                ToolKind::Other,
                None,
                Some(desk_protocol::ServerErrorInfo {
                    code: Some("E_SECRET".to_string()),
                    message: "[REDACTED sha256:0123456789ab]".to_string(),
                    retryable: None,
                    resets_at: None,
                }),
                None,
                Some(1),
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("failed no-cmd coded redacted error view");
        assert_eq!(
            failed_no_cmd_with_coded_redacted_error.body,
            REDACTED_OUTPUT_NOTICE
        );
        assert_eq!(
            failed_no_cmd_with_coded_redacted_error
                .error_summary
                .as_deref(),
            Some("E_SECRET")
        );

        let failed_cmd_with_redacted_error_only = item_to_view(
            &mk_record(mk_tool(
                "redacted-cmd-err-only",
                ItemStatus::Failed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some("printenv"),
                Some(desk_protocol::ServerErrorInfo {
                    code: Some("E_SECRET".to_string()),
                    message: r#"{"message":"[REDACTED sha256:0123456789ab]"}"#.to_string(),
                    retryable: None,
                    resets_at: None,
                }),
                None,
                Some(1),
                None,
            )),
            None,
            &mut days,
        )
        .expect("failed command redacted error only view");
        assert_eq!(failed_cmd_with_redacted_error_only.body, "printenv");
        assert_eq!(
            failed_cmd_with_redacted_error_only.error_summary.as_deref(),
            Some("E_SECRET: 비밀 값이 있을 수 있어 출력을 가렸어요.")
        );

        let failed_cmd_with_unknown_marker = item_to_view(
            &mk_record(mk_tool(
                "redacted-cmd-unknown",
                ItemStatus::Failed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some("printenv"),
                Some(desk_protocol::ServerErrorInfo {
                    code: None,
                    message: "[REDACTED]".to_string(),
                    retryable: None,
                    resets_at: None,
                }),
                None,
                Some(1),
                Some("[REDACTED]"),
            )),
            None,
            &mut days,
        )
        .expect("failed command unknown marker view");
        assert_eq!(failed_cmd_with_unknown_marker.body, "printenv");
        assert_eq!(failed_cmd_with_unknown_marker.error_summary, None);

        let running = item_to_view(
            &mk_record(mk_tool(
                "redacted-running",
                ItemStatus::InProgress,
                "unknown-provider:running_tool",
                ToolKind::Unknown,
                None,
                None,
                None,
                None,
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("running redacted view");
        assert_eq!(running.body, REDACTED_OUTPUT_NOTICE);
        assert_eq!(running.meta.as_deref(), Some("실행 중"));
        assert_eq!(running.error_summary, None);

        let tool_result_err = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-err",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "output": "[REDACTED sha256:0123456789ab]"
            }))),
            None,
            &mut days,
        )
        .expect("tool_result redacted error view");
        assert_eq!(tool_result_err.body, REDACTED_OUTPUT_NOTICE);
        assert_ne!(tool_result_err.body, "결과 수신 완료");
        assert_eq!(tool_result_err.meta.as_deref(), Some("실패"));
        assert_eq!(tool_result_err.error_summary, None);

        let tool_result_msg_marker = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-msg",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "message": "[REDACTED sha256:0123456789ab]",
                "output": "[REDACTED sha256:0123456789ab]"
            }))),
            None,
            &mut days,
        )
        .expect("tool_result redacted message view");
        assert_eq!(tool_result_msg_marker.body, REDACTED_OUTPUT_NOTICE);
        assert_eq!(tool_result_msg_marker.error_summary, None);

        let tool_result_msg_only_marker = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-msg-only",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "message": "[REDACTED sha256:0123456789ab]"
            }))),
            None,
            &mut days,
        )
        .expect("tool_result redacted message only view");
        assert_eq!(tool_result_msg_only_marker.body, "결과 수신 완료");
        assert_eq!(
            tool_result_msg_only_marker.error_summary.as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );

        let tool_result_msg_unknown = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-msg-unknown",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "summary": "[REDACTED]"
            }))),
            None,
            &mut days,
        )
        .expect("tool_result unknown summary view");
        assert_eq!(tool_result_msg_unknown.body, "결과 수신 완료");
        assert_eq!(tool_result_msg_unknown.error_summary, None);

        let tool_result_err_field = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-err-field",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "error": { "message": "[REDACTED sha256:0123456789ab]" }
            }))),
            None,
            &mut days,
        )
        .expect("tool_result redacted error field view");
        assert_eq!(tool_result_err_field.body, "결과 수신 완료");
        assert_eq!(tool_result_err_field.meta.as_deref(), Some("실패"));
        assert_eq!(
            tool_result_err_field.error_summary.as_deref(),
            Some(REDACTED_OUTPUT_NOTICE)
        );

        let tool_result_err_nested_unknown = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-redacted-err-nested-unknown",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": true,
                "error": { "message": r#"{"error":"[REDACTED]"}"# }
            }))),
            None,
            &mut days,
        )
        .expect("tool_result redacted nested unknown error view");
        assert_eq!(tool_result_err_nested_unknown.body, "결과 수신 완료");
        assert_eq!(tool_result_err_nested_unknown.error_summary, None);

        let long_cmd = "x".repeat(200);
        let long_cmd_redacted = item_to_view(
            &mk_record(mk_tool(
                "redacted-long-cmd",
                ItemStatus::Completed,
                "unknown-provider:shell",
                ToolKind::Command,
                Some(&long_cmd),
                None,
                Some(5),
                Some(0),
                Some("[REDACTED sha256:0123456789ab]"),
            )),
            None,
            &mut days,
        )
        .expect("long command redacted view");
        assert!(long_cmd_redacted.body.ends_with(REDACTED_OUTPUT_NOTICE));
        assert!(long_cmd_redacted.body.chars().count() <= MAX_INLINE_SUMMARY_CHARS);

        let tool_result_msg_mcp_marker = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-msg-mcp-marker",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": false,
                "message": r#"{"tool":"[REDACTED sha256:0123456789ab]"}"#
            }))),
            None,
            &mut days,
        )
        .expect("tool_result message mcp marker view");
        assert_eq!(tool_result_msg_mcp_marker.body, "결과 수신 완료");
        assert!(!tool_result_msg_mcp_marker.body.contains("[REDACTED"));

        let tool_result_msg_changes_marker = item_to_view(
            &mk_record(Item::Other(serde_json::json!({
                "id": "tr-msg-changes-marker",
                "type": "tool_result",
                "toolName": "unknown-provider:result",
                "isError": false,
                "message": r#"{"changes":[{"path":"[REDACTED sha256:0123456789ab]"}]}"#
            }))),
            None,
            &mut days,
        )
        .expect("tool_result message changes marker view");
        assert_eq!(tool_result_msg_changes_marker.body, "결과 수신 완료");
        assert!(!tool_result_msg_changes_marker.body.contains("[REDACTED"));

        let redacted_input_ok_output = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "redacted-input-ok-output".to_string(),
                status: ItemStatus::Completed,
                tool_name: "unknown-provider:prompt_tool".to_string(),
                tool_kind: ToolKind::Unknown,
                title: None,
                input: Some(serde_json::json!({
                    "prompt": "[REDACTED sha256:0123456789ab]"
                })),
                output: Some(ToolOutput {
                    text: "all passed".to_string(),
                    truncated: false,
                    total_bytes: None,
                    artifact_id: None,
                }),
                error: None,
                duration_ms: Some(4),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("redacted input ok output view");
        assert_eq!(redacted_input_ok_output.body, "all passed");
        assert!(
            !redacted_input_ok_output
                .body
                .contains(REDACTED_OUTPUT_NOTICE)
        );
        assert!(!redacted_input_ok_output.body.contains("[REDACTED"));

        let redacted_input_no_output = item_to_view(
            &mk_record(Item::ToolCall(Box::new(ToolCallItemFields {
                id: "redacted-input-no-output".to_string(),
                status: ItemStatus::Completed,
                tool_name: "unknown-provider:prompt_tool".to_string(),
                tool_kind: ToolKind::Unknown,
                title: None,
                input: Some(serde_json::json!({
                    "prompt": "[REDACTED sha256:0123456789ab]"
                })),
                output: None,
                error: None,
                duration_ms: Some(4),
                command: None,
                cwd: None,
                exit_code: None,
                path: None,
                query: None,
                url: None,
                server: None,
                tool: None,
                action: None,
                changes: None,
            }))),
            None,
            &mut days,
        )
        .expect("redacted input no output view");
        assert_eq!(
            redacted_input_no_output.body,
            "unknown-provider:prompt_tool"
        );
        assert!(
            !redacted_input_no_output
                .body
                .contains(REDACTED_OUTPUT_NOTICE)
        );
        assert!(!redacted_input_no_output.body.contains("[REDACTED"));
    }

    #[test]
    fn cli_update_poller_guard_blocks_duplicates_and_releases_on_drop() {
        let pollers = Arc::new(Mutex::new(std::collections::HashSet::new()));
        let first = CliUpdatePollerGuard::try_acquire(pollers.clone(), 7, "claude".to_string());
        assert!(first.is_some());
        let dup = CliUpdatePollerGuard::try_acquire(pollers.clone(), 7, "claude".to_string());
        assert!(dup.is_none());
        let other_provider =
            CliUpdatePollerGuard::try_acquire(pollers.clone(), 7, "codex".to_string());
        assert!(other_provider.is_some());
        drop(first);
        let reacquired =
            CliUpdatePollerGuard::try_acquire(pollers.clone(), 7, "claude".to_string());
        assert!(reacquired.is_some());
    }

    #[test]
    fn backend_room_outbox_dir_ignores_empty_and_keeps_first_explicit_path() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, _rx) = async_channel::unbounded();
        let backend = BackendController::new(rt, tx)
            .with_room_outbox_dir(Some(std::path::PathBuf::from("   ")));
        assert_eq!(backend.room_outbox_dir.get(), None);

        let first = std::path::PathBuf::from("/tmp/isolated-home-a/pending-rooms");
        let second = std::path::PathBuf::from("/tmp/isolated-home-b/pending-rooms");
        backend.set_room_outbox_dir(Some(first.clone()));
        backend.set_room_outbox_dir(Some(second));
        assert_eq!(backend.room_outbox_dir.get(), Some(&first));
    }

    #[test]
    fn respond_session_question_rejects_af_and_approval_locally_and_parses_receipt() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&rt), tx);

        backend.respond_session_question(
            "af:proj:card-1".to_string(),
            "sess-1".to_string(),
            "req-1".to_string(),
            RuntimeResponse::Cancel,
        );
        backend.respond_session_question(
            "inb-q-1".to_string(),
            "sess-1".to_string(),
            "req-1".to_string(),
            RuntimeResponse::Approval {
                decision: ApprovalDecision::AllowOnce,
                message: None,
                decided_by: None,
            },
        );

        let mut err_count = 0usize;
        rt.block_on(async {
            while let Ok(Ok(msg)) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                if let Some(BackendMsg::SessionQuestionRespondResult { result, .. }) =
                    msg.for_connection(backend.connection_generation())
                {
                    assert!(result.is_err());
                    err_count += 1;
                }
            }
        });
        assert_eq!(err_count, 2);
    }

    #[test]
    fn answer_swarm_decision_emits_typed_result_and_rejects_invalid_or_disconnected() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("rt"),
        );
        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&rt), tx);
        let conn_gen = backend.connection_generation();

        let item: desk_protocol::InboxItem = serde_json::from_value(serde_json::json!({
            "id": "af:proj-1:card-3:question:0",
            "kind": "question",
            "status": "open",
            "priority": "high",
            "notify": "needs_you",
            "title": "설정 변경",
            "body": "기존 설정을 유지할까요?",
            "projectId": "proj-1",
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z",
            "resolution": {
                "af": {
                    "op": "act",
                    "endpoint": "/api/af/act",
                    "body": {
                        "project": "proj-1",
                        "run": "run-3",
                        "op": "decide",
                        "index": 0,
                        "action_key": "[\"decide\",null,null,null,\"dec-1\",null]"
                    },
                    "project": "proj-1",
                    "cardKey": "card-3",
                    "run": "run-3",
                    "action": {
                        "op": "decide",
                        "label": "설정 변경",
                        "decision": "dec-1",
                        "question": "기존 설정을 유지할까요?",
                        "choices": [
                            {
                                "label": "유지",
                                "argv": ["decision", "answer", "--worktree", "/tmp/wt", "--run", "run-3", "--option", "1", "--if-unanswered", "--", "dec-1"]
                            },
                            {
                                "label": "변경",
                                "argv": ["decision", "answer", "--worktree", "/tmp/wt", "--run", "run-3", "--option", "2", "--if-unanswered", "--", "dec-1"]
                            }
                        ]
                    }
                }
            }
        }))
        .expect("canonical af inbox item");
        let decision =
            desk_protocol::orchestration::swarm_batches::SwarmDecision::from_inbox(&item)
                .expect("swarm decision");

        backend.answer_swarm_decision(
            conn_gen,
            1,
            "batch-1".to_string(),
            decision.clone(),
            RuntimeResponse::Cancel,
        );
        backend.answer_swarm_decision(
            conn_gen,
            1,
            "batch-1".to_string(),
            decision.clone(),
            RuntimeResponse::Approval {
                decision: ApprovalDecision::AllowOnce,
                message: None,
                decided_by: None,
            },
        );
        backend.answer_swarm_decision(
            conn_gen,
            1,
            "batch-1".to_string(),
            decision,
            RuntimeResponse::Answer {
                answers: std::collections::BTreeMap::from([(
                    "decision".to_string(),
                    vec!["choice-0".to_string()],
                )]),
            },
        );

        let mut typed_errors = 0usize;
        rt.block_on(async {
            while let Ok(Ok(msg)) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                match msg.for_connection(conn_gen) {
                    Some(BackendMsg::SwarmDecisionAnswered {
                        connection,
                        project_id,
                        batch_id,
                        inbox_id,
                        run_id,
                        result,
                        ..
                    }) => {
                        assert_eq!(connection, conn_gen);
                        assert_eq!(project_id, "proj-1");
                        assert_eq!(batch_id, "batch-1");
                        assert_eq!(inbox_id, "af:proj-1:card-3:question:0");
                        assert_eq!(run_id, "run-3");
                        let err = result.expect_err("expected local rejection");
                        assert!(!err.is_stale);
                        typed_errors += 1;
                    }
                    Some(BackendMsg::SessionQuestionRespondResult { .. }) => {
                        panic!("AF decision must never impersonate SessionQuestionRespondResult");
                    }
                    _ => {}
                }
            }
        });
        assert_eq!(typed_errors, 3);
    }

    #[test]
    fn swarm_decision_answer_error_classifies_stale_vs_retryable_and_connection_scope() {
        let stale_conflict = SwarmDecisionAnswerError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"action_unavailable","message":"Run is no longer waiting for human action on the live board."}}"#.to_string(),
        });
        assert!(stale_conflict.is_stale);
        assert!(stale_conflict.should_refresh);

        let transient_board = SwarmDecisionAnswerError::from_desk_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"action_unavailable","message":"Live board refresh failed before executing action."}}"#.to_string(),
        });
        assert!(!transient_board.is_stale);
        assert!(transient_board.should_refresh);

        let forbidden = SwarmDecisionAnswerError::from_desk_error(&DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"owner_approval_required","message":"owner required"}}"#
                .to_string(),
        });
        assert!(!forbidden.is_stale);
        assert!(!forbidden.should_refresh);

        let msg = BackendMsg::SwarmDecisionAnswered {
            connection: 2,
            project_id: "proj-1".to_string(),
            project_generation: 1,
            batch_id: "batch-1".to_string(),
            inbox_id: "af:proj-1:card-1:question:0".to_string(),
            run_id: "run-1".to_string(),
            action_key: "ak-1".to_string(),
            result: Ok(()),
        };
        assert!(msg.is_from_previous_quota_connection(3));
        assert!(!msg.is_from_previous_quota_connection(2));
    }

    #[test]
    fn format_start_session_error_never_leaks_raw_http_body_html_or_secrets() {
        let http = |status: u16, body: &str| {
            format_start_session_error(&DeskError::HttpStatus {
                status,
                message: body.to_string(),
            })
        };
        assert_eq!(
            http(
                403,
                r#"{"error":{"code":"protected_path","message":"이 폴더에서는 실행할 수 없어요."}}"#
            ),
            "이 폴더에서는 실행할 수 없어요."
        );
        assert_eq!(
            http(
                409,
                r#"{"error":{"code":"invalid_session_cwd","message":"이 프로젝트 폴더의 실제 위치를 확인할 수 없어요."}}"#
            ),
            "이 프로젝트 폴더의 실제 위치를 확인할 수 없어요."
        );
        assert_eq!(
            http(
                403,
                r#"{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"#
            ),
            "이 기기에서는 새 대화를 시작할 권한이 없어요."
        );
        for (status, body) in [
            (400, "not-json Bearer secret-jwt sk-ant-123456"),
            (
                403,
                "<!DOCTYPE html><html><body><script>secret=sk-ant-123456</script></body></html>",
            ),
            (
                403,
                r#"{"error":{"code":"protected_path","message":"<script>alert(1)</script>"}}"#,
            ),
            (409, "{invalid-json token=supersecret123"),
            (422, "<html>bad input sk-proj-999999</html>"),
            (500, "internal trace password=my-secret"),
        ] {
            let shown = http(status, body);
            assert_eq!(
                shown,
                format!("새 대화를 시작하지 못했어요 (HTTP {status})."),
                "{status}: {body}"
            );
            assert!(!shown.contains("secret"));
            assert!(!shown.contains("sk-"));
            assert!(!shown.contains("<script"));
            assert!(!shown.contains("<html"));
        }
    }

    #[test]
    fn build_thread_items_filters_queued_and_cancelled_owner_user_messages() {
        let snap: SessionSnapshot = serde_json::from_value(serde_json::json!({
            "seq": 5,
            "session": {
                "id": "s1",
                "provider": "fake",
                "status": "running"
            },
            "turns": [
                { "id": "t-done", "threadId": "th1", "sessionId": "s1", "status": "completed" },
                { "id": "t-q", "threadId": "th1", "sessionId": "s1", "status": "queued" }
            ],
            "items": [
                {
                    "id": "i-ok",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "t-done",
                    "position": 1,
                    "createdAt": "2026-12-01T00:00:00Z",
                    "item": {
                        "id": "i-ok",
                        "kind": "user_message",
                        "status": "completed",
                        "input": { "text": "visible owner", "attachments": [], "origin": "owner" }
                    }
                },
                {
                    "id": "i-queued",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "t-q",
                    "position": 2,
                    "createdAt": "2026-12-01T00:01:00Z",
                    "item": {
                        "id": "i-queued",
                        "kind": "user_message",
                        "status": "in_progress",
                        "input": { "text": "hidden queued", "attachments": [], "origin": "owner" }
                    }
                },
                {
                    "id": "i-cancelled",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "t-done",
                    "position": 3,
                    "createdAt": "2026-12-01T00:02:00Z",
                    "item": {
                        "id": "i-cancelled",
                        "kind": "user_message",
                        "status": "cancelled",
                        "input": { "text": "hidden cancelled", "attachments": [], "origin": "owner" }
                    }
                },
                {
                    "id": "i-non-owner-cancelled",
                    "sessionId": "s1",
                    "threadId": "th1",
                    "turnId": "t-done",
                    "position": 4,
                    "createdAt": "2026-12-01T00:03:00Z",
                    "item": {
                        "id": "i-non-owner-cancelled",
                        "kind": "user_message",
                        "status": "cancelled",
                        "input": { "text": "visible non-owner", "attachments": [], "origin": "system" }
                    }
                }
            ]
        }))
        .expect("parse queued snapshot");

        let views = build_thread_items(&snap);
        let bodies: Vec<&str> = views.iter().map(|v| v.body.as_str()).collect();
        assert_eq!(bodies, vec!["visible owner", "visible non-owner"]);
    }

    #[test]
    fn sanitize_queue_error_ko_never_leaks_raw_http_body() {
        let raw = DeskError::HttpStatus {
            status: 500,
            message: "internal trace sk-secret-123".to_string(),
        };
        let shown = sanitize_queue_error_ko(&raw, "대기 메시지를 수정하지 못했어요.");
        assert_eq!(shown, "대기 메시지를 수정하지 못했어요.");
        assert!(!shown.contains("sk-secret"));
    }

    #[test]
    fn extract_error_resets_at_preserves_same_turn_and_latest_limit_only() {
        let snap: SessionSnapshot = serde_json::from_value(serde_json::json!({
            "seq": 20,
            "session": {
                "id": "sess-1",
                "provider": "claude",
                "status": "failed",
                "rootThreadId": "th-root"
            },
            "turns": [
                {
                    "id": "t-1",
                    "threadId": "th-root",
                    "sessionId": "sess-1",
                    "status": "failed",
                    "startedAt": "2026-12-27T08:00:00Z",
                    "rowId": 1,
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit 1",
                        "resetsAt": "2099-01-01T00:00:00Z"
                    }
                },
                {
                    "id": "t-2",
                    "threadId": "th-root",
                    "sessionId": "sess-1",
                    "status": "failed",
                    "startedAt": "2026-12-27T09:00:00Z",
                    "rowId": 2,
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit 2",
                        "resetsAt": "2099-01-01T02:00:00Z"
                    }
                }
            ],
            "items": [
                {
                    "sessionId": "sess-1",
                    "threadId": "th-root",
                    "turnId": "t-1",
                    "position": 1,
                    "item": {
                        "id": "err-1",
                        "kind": "error",
                        "status": "failed",
                        "error": {
                            "code": "usage_limit_reached",
                            "message": "limit 1"
                        }
                    }
                },
                {
                    "sessionId": "sess-1",
                    "threadId": "th-root",
                    "turnId": "t-2",
                    "position": 1,
                    "item": {
                        "id": "err-2",
                        "kind": "error",
                        "status": "failed",
                        "error": {
                            "code": "other_error",
                            "message": "unrelated"
                        }
                    }
                }
            ]
        }))
        .expect("decode snapshot");

        let (item_map, latest_turn_id, latest_reset) = extract_error_resets_at(&snap);
        assert_eq!(
            item_map.get("err-1").map(String::as_str),
            Some("2099-01-01T00:00:00Z")
        );
        assert_eq!(item_map.get("err-2"), None);
        assert_eq!(latest_turn_id.as_deref(), Some("t-2"));
        assert_eq!(latest_reset.as_deref(), Some("2099-01-01T02:00:00Z"));
    }

    #[test]
    fn extract_error_resets_at_fails_closed_when_root_thread_is_unknown_or_ambiguous() {
        let missing_root: SessionSnapshot = serde_json::from_value(serde_json::json!({
            "seq": 21,
            "session": {
                "id": "sess-no-root",
                "provider": "claude",
                "status": "failed"
            },
            "threads": [
                { "id": "th-child", "sessionId": "sess-no-root", "parentThreadId": "th-parent" }
            ],
            "turns": [
                {
                    "id": "t-child",
                    "threadId": "th-child",
                    "sessionId": "sess-no-root",
                    "status": "failed",
                    "startedAt": "2026-12-27T09:00:00Z",
                    "rowId": 1,
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit",
                        "resetsAt": "2099-01-01T02:00:00Z"
                    }
                }
            ]
        }))
        .expect("decode missing root");
        let (_, latest_id, latest_reset) = extract_error_resets_at(&missing_root);
        assert_eq!(latest_id, None);
        assert_eq!(latest_reset, None);

        let inferred_root: SessionSnapshot = serde_json::from_value(serde_json::json!({
            "seq": 22,
            "session": {
                "id": "sess-inferred",
                "provider": "claude",
                "status": "failed"
            },
            "threads": [
                { "id": "th-root", "sessionId": "sess-inferred", "parentThreadId": null },
                { "id": "th-sub", "sessionId": "sess-inferred", "parentThreadId": "th-root" }
            ],
            "turns": [
                {
                    "id": "t-root",
                    "threadId": "th-root",
                    "sessionId": "sess-inferred",
                    "status": "failed",
                    "startedAt": "2026-12-27T09:00:00Z",
                    "rowId": 1,
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit",
                        "resetsAt": "2099-01-01T02:00:00Z"
                    }
                }
            ]
        }))
        .expect("decode inferred root");
        let (_, inferred_id, inferred_reset) = extract_error_resets_at(&inferred_root);
        assert_eq!(inferred_id.as_deref(), Some("t-root"));
        assert_eq!(inferred_reset.as_deref(), Some("2099-01-01T02:00:00Z"));

        let ambiguous_roots: SessionSnapshot = serde_json::from_value(serde_json::json!({
            "seq": 23,
            "session": {
                "id": "sess-ambig",
                "provider": "claude",
                "status": "failed"
            },
            "threads": [
                { "id": "th-a", "sessionId": "sess-ambig" },
                { "id": "th-b", "sessionId": "sess-ambig" }
            ],
            "turns": [
                {
                    "id": "t-a",
                    "threadId": "th-a",
                    "sessionId": "sess-ambig",
                    "status": "failed",
                    "startedAt": "2026-12-27T09:00:00Z",
                    "rowId": 1,
                    "error": {
                        "code": "usage_limit_reached",
                        "message": "limit",
                        "resetsAt": "2099-01-01T02:00:00Z"
                    }
                }
            ]
        }))
        .expect("decode ambiguous roots");
        let (_, ambig_id, ambig_reset) = extract_error_resets_at(&ambiguous_roots);
        assert_eq!(ambig_id, None);
        assert_eq!(ambig_reset, None);
    }

    #[test]
    fn resolve_reinstall_refresh_providers_uses_registry_ids_and_trigger_fallback() {
        let dynamic = vec![
            "acme-ai".to_string(),
            "beta-cli".to_string(),
            "acme-ai".to_string(),
            " ".to_string(),
        ];
        assert_eq!(
            resolve_reinstall_refresh_providers("gamma-cli", &dynamic),
            vec!["acme-ai", "beta-cli", "gamma-cli"]
        );
        assert_eq!(
            resolve_reinstall_refresh_providers("acme-ai", &[]),
            vec!["acme-ai"]
        );
    }

    #[test]
    fn g3_preview_mcp_servers_caches_coalesces_and_invalidates() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("rt"),
        );
        let hits = Arc::new(AtomicU64::new(0));
        let hits_srv = Arc::clone(&hits);
        let (addr, server) = rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 2048];
                    if stream.read(&mut buf).await.unwrap_or(0) == 0 {
                        continue;
                    }
                    let n = hits_srv.fetch_add(1, Ordering::AcqRel) + 1;
                    let body = serde_json::json!({
                        "servers": [{
                            "id": format!("inst-{n}"),
                            "name": "테스트",
                            "transport": "stdio",
                            "status": "ready"
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            (addr, server)
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&rt), tx);
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).expect("c"))
                .expect("client");
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

        rt.block_on(async {
            backend.refresh_mcp_preview(Some("proj-1".into()), Some("bot-1".into()));
            let first = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("first timeout")
                .expect("first msg");
            assert!(matches!(
                &first,
                BackendMsg::McpPreviewLoaded { servers, .. }
                    if servers.first().map(|s| s.id.as_str()) == Some("inst-1")
            ));
            assert_eq!(hits.load(Ordering::Acquire), 1);

            for _ in 0..9 {
                backend.refresh_mcp_preview(Some("proj-1".into()), Some("bot-1".into()));
                let cached = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                    .await
                    .expect("cached timeout")
                    .expect("cached msg");
                assert!(matches!(
                    &cached,
                    BackendMsg::McpPreviewLoaded { servers, .. }
                        if servers.first().map(|s| s.id.as_str()) == Some("inst-1")
                ));
            }
            assert_eq!(hits.load(Ordering::Acquire), 1);

            backend.invalidate_mcp_preview_cache();
            backend.refresh_mcp_preview(Some("proj-1".into()), Some("bot-1".into()));
            let after_mut = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("mut timeout")
                .expect("mut msg");
            assert!(matches!(
                &after_mut,
                BackendMsg::McpPreviewLoaded { servers, .. }
                    if servers.first().map(|s| s.id.as_str()) == Some("inst-2")
            ));
            assert_eq!(hits.load(Ordering::Acquire), 2);

            install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);
            backend.refresh_mcp_preview(Some("proj-1".into()), Some("bot-1".into()));
            let after_conn = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("conn timeout")
                .expect("conn msg");
            assert!(matches!(
                &after_conn,
                BackendMsg::McpPreviewLoaded { servers, .. }
                    if servers.first().map(|s| s.id.as_str()) == Some("inst-3")
            ));
            assert_eq!(hits.load(Ordering::Acquire), 3);

            backend.invalidate_mcp_preview_cache();
            for _ in 0..5 {
                backend.refresh_mcp_preview(Some("proj-2".into()), None);
            }
            let coalesced = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("coalesced timeout")
                .expect("coalesced msg");
            assert!(matches!(
                &coalesced,
                BackendMsg::McpPreviewLoaded { servers, .. }
                    if servers.first().map(|s| s.id.as_str()) == Some("inst-4")
            ));
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(hits.load(Ordering::Acquire), 4);
        });

        server.abort();
        drop(backend);
    }

    #[tokio::test]
    async fn g2_reconnect_emits_zero_extra_snapshots_on_bound_and_one_on_resync() {
        use base64::Engine as _;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        async fn ws_send_text(stream: &mut tokio::net::TcpStream, text: &str) -> bool {
            let bytes = text.as_bytes();
            let mut frame = Vec::with_capacity(bytes.len() + 4);
            frame.push(0x81);
            if bytes.len() < 126 {
                frame.push(bytes.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(bytes);
            stream.write_all(&frame).await.is_ok()
        }

        async fn ws_read_one_frame(stream: &mut tokio::net::TcpStream) -> bool {
            let mut hdr = [0u8; 2];
            if stream.read_exact(&mut hdr).await.is_err() {
                return false;
            }
            let masked = (hdr[1] & 0x80) != 0;
            let len = (hdr[1] & 0x7f) as usize;
            let ext_len = if len == 126 {
                let mut b = [0u8; 2];
                if stream.read_exact(&mut b).await.is_err() {
                    return false;
                }
                u16::from_be_bytes(b) as usize
            } else {
                len
            };
            let mask_bytes = if masked { 4 } else { 0 };
            let mut rest = vec![0u8; mask_bytes + ext_len];
            stream.read_exact(&mut rest).await.is_ok()
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let snapshot_hits = Arc::new(AtomicU64::new(0));
        let snapshot_hits_srv = Arc::clone(&snapshot_hits);
        let ws_round = Arc::new(AtomicU64::new(0));
        let ws_round_srv = Arc::clone(&ws_round);
        let drop_first = Arc::new(tokio::sync::Notify::new());
        let drop_first_srv = Arc::clone(&drop_first);
        let send_resync = Arc::new(tokio::sync::Notify::new());
        let send_resync_srv = Arc::clone(&send_resync);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let Ok(n) = stream.read(&mut buf).await else {
                    continue;
                };
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                if req.starts_with("GET /api/snapshot ") {
                    let count = snapshot_hits_srv.fetch_add(1, Ordering::AcqRel) + 1;
                    let body = serde_json::json!({
                        "seq": count * 10,
                        "runner": { "state": "connected" },
                        "projects": [],
                        "sessions": [],
                        "inbox": []
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    continue;
                }
                if req.starts_with("GET /ws ") {
                    let key = req
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("sec-websocket-key")
                                .then(|| v.trim().to_string())
                        })
                        .unwrap_or_default();
                    let accept_src = format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
                    let digest = ring::digest::digest(
                        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
                        accept_src.as_bytes(),
                    );
                    let accept = base64::engine::general_purpose::STANDARD.encode(digest.as_ref());
                    let upgrade = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    let round = ws_round_srv.fetch_add(1, Ordering::AcqRel);
                    let drop_notify = Arc::clone(&drop_first_srv);
                    let resync_notify = Arc::clone(&send_resync_srv);
                    tokio::spawn(async move {
                        if stream.write_all(upgrade.as_bytes()).await.is_err() {
                            return;
                        }
                        let cid = format!("wsc_g2_round_{round}");
                        let hello = serde_json::json!({
                            "type": "hello",
                            "protocolVersion": 1,
                            "serverVersion": "0.1.0",
                            "seq": 10,
                            "connectionId": cid
                        })
                        .to_string();
                        if !ws_send_text(&mut stream, &hello).await {
                            return;
                        }
                        if !ws_read_one_frame(&mut stream).await {
                            return;
                        }
                        if round == 0 {
                            drop_notify.notified().await;
                            let _ = stream.write_all(&[0x88, 0x00]).await;
                            return;
                        }
                        resync_notify.notified().await;
                        let resync = serde_json::json!({
                            "type": "resync",
                            "reason": "gap",
                            "seq": 20
                        })
                        .to_string();
                        let _ = ws_send_text(&mut stream, &resync).await;
                        while ws_read_one_frame(&mut stream).await {}
                    });
                }
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).expect("cfg");
        let client = DeskClient::new(cfg).expect("client");
        let rt_slot = Arc::new(Mutex::new(None));
        let rt_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded();
        let rt_slot_run = Arc::clone(&rt_slot);
        let rt_gen_run = Arc::clone(&rt_gen);
        let task = tokio::spawn(async move {
            start_realtime_on(client, rt_slot_run, rt_gen_run, 1, tx).await;
        });

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if matches!(rx.recv().await, Ok(BackendMsg::RealtimeConnectionBound)) {
                    break;
                }
            }
        })
        .await
        .expect("initial bound");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(snapshot_hits.load(Ordering::Acquire), 1);

        drop_first.notify_one();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match rx.recv().await {
                    Ok(BackendMsg::RealtimeConnectionBound) => break,
                    Ok(BackendMsg::RealtimeResynced | BackendMsg::RealtimeGapResynced) => {
                        panic!("clean reconnect must not emit resync");
                    }
                    Err(_) => panic!("channel closed"),
                    _ => {}
                }
            }
        })
        .await
        .expect("reconnect bound");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(snapshot_hits.load(Ordering::Acquire), 1);

        send_resync.notify_one();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match rx.recv().await {
                    Ok(BackendMsg::RealtimeGapResynced) => break,
                    Ok(BackendMsg::RealtimeResynced) => {
                        panic!("ws resync must map to RealtimeGapResynced");
                    }
                    Err(_) => panic!("channel closed"),
                    _ => {}
                }
            }
        })
        .await
        .expect("gap resync");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(snapshot_hits.load(Ordering::Acquire), 2);

        rt_gen.store(2, Ordering::Release);
        let handle = rt_slot.lock().expect("slot").take();
        if let Some(h) = handle {
            h.shutdown().await;
        }
        task.abort();
        server.abort();
    }

    #[test]
    fn g5_jittered_reconnect_backoff_stays_within_20_percent_and_cap() {
        let initial = Duration::from_secs(1);
        let max = Duration::from_secs(60);
        for attempt in 0..8u32 {
            let expected_base = initial.saturating_mul(1u32 << attempt).min(max);
            let lo = Duration::from_nanos((expected_base.as_nanos() * 4 / 5) as u64);
            let hi = Duration::from_nanos((expected_base.as_nanos() * 6 / 5) as u64).min(max);
            let mut distinct = std::collections::BTreeSet::new();
            for seed in 0..64u64 {
                let mut backoff = BoundedReconnectBackoff::new(initial, max).with_jitter_seed(seed);
                for _ in 0..attempt {
                    let _ = backoff.next_delay();
                }
                let d = backoff.next_delay();
                assert!(
                    d >= lo && d <= hi,
                    "attempt={attempt} seed={seed} d={d:?} not in [{lo:?}, {hi:?}]"
                );
                assert!(d <= max);
                distinct.insert(d);
            }
            assert!(
                distinct.len() > 1,
                "attempt={attempt} must spread delays across seeds"
            );
        }
        let mut a = BoundedReconnectBackoff::new(initial, max).with_jitter_seed(42);
        let mut b = BoundedReconnectBackoff::new(initial, max).with_jitter_seed(42);
        for _ in 0..6 {
            assert_eq!(a.next_delay(), b.next_delay());
        }
        let seeds: std::collections::BTreeSet<u64> =
            (0..16).map(|_| snapshot_jitter_seed()).collect();
        assert_eq!(seeds.len(), 16);
    }

    #[test]
    fn g3_mcp_preview_cache_respects_ttl_and_rejects_stale_epoch_finish() {
        let mut cache = McpPreviewCache::default();
        let t0 = Instant::now();
        let key = (1, Some("proj-1".to_string()), None);
        let McpPreviewFetchStart::Fetch { epoch } = cache.begin(key.clone(), false, t0) else {
            panic!("expected initial fetch");
        };
        assert!(matches!(
            cache.begin(key.clone(), false, t0),
            McpPreviewFetchStart::Coalesced
        ));
        let server = McpPreviewServer {
            id: "srv-1".to_string(),
            name: "n".to_string(),
            transport: "stdio".to_string(),
            status: desk_protocol::McpPreviewStatus::Ready,
            scope: None,
        };
        assert!(cache.finish(epoch, &key, Some(vec![server.clone()]), true, t0));
        assert!(matches!(
            cache.begin(key.clone(), false, t0 + Duration::from_secs(59)),
            McpPreviewFetchStart::Hit(ref list) if list.len() == 1 && list[0].id == "srv-1"
        ));
        assert!(matches!(
            cache.begin(key.clone(), false, t0 + Duration::from_secs(60)),
            McpPreviewFetchStart::Fetch { .. }
        ));
        let McpPreviewFetchStart::Fetch { epoch: stale_epoch } =
            cache.begin(key.clone(), true, t0 + Duration::from_secs(61))
        else {
            panic!("expected forced fetch");
        };
        cache.invalidate_all();
        assert!(!cache.finish(
            stale_epoch,
            &key,
            Some(vec![server]),
            true,
            t0 + Duration::from_secs(62),
        ));
        assert!(matches!(
            cache.begin(key, false, t0 + Duration::from_secs(62)),
            McpPreviewFetchStart::Fetch { .. }
        ));
    }

    #[test]
    fn g3_in_flight_invalidation_retries_once_and_emits_fresh_preview() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("rt"),
        );
        let hits = Arc::new(AtomicU64::new(0));
        let hits_srv = Arc::clone(&hits);
        let first_started = Arc::new(tokio::sync::Notify::new());
        let first_started_srv = Arc::clone(&first_started);
        let release_first = Arc::new(tokio::sync::Notify::new());
        let release_first_srv = Arc::clone(&release_first);

        let (addr, server) = rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let server = tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 2048];
                    if stream.read(&mut buf).await.unwrap_or(0) == 0 {
                        continue;
                    }
                    let n = hits_srv.fetch_add(1, Ordering::AcqRel) + 1;
                    if n == 1 {
                        first_started_srv.notify_one();
                        release_first_srv.notified().await;
                    }
                    let body = serde_json::json!({
                        "servers": [{
                            "id": format!("inst-{n}"),
                            "name": "테스트",
                            "transport": "stdio",
                            "status": "ready"
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            (addr, server)
        });

        let (tx, rx) = async_channel::unbounded();
        let backend = BackendController::new(Arc::clone(&rt), tx);
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "t".repeat(32)).expect("c"))
                .expect("client");
        install_desk_client(&backend.client_slot, &backend.realtime_gen, &client);

        rt.block_on(async {
            backend.refresh_mcp_preview(Some("proj-retry".into()), None);
            tokio::time::timeout(Duration::from_secs(3), first_started.notified())
                .await
                .expect("first started");
            backend.invalidate_mcp_preview_cache();
            release_first.notify_one();

            let msg = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .expect("fresh preview timeout")
                .expect("fresh preview msg");
            assert!(matches!(
                &msg,
                BackendMsg::McpPreviewLoaded { servers, .. }
                    if servers.first().map(|s| s.id.as_str()) == Some("inst-2")
            ));
            assert!(rx.try_recv().is_err());
            assert_eq!(hits.load(Ordering::Acquire), 2);
        });

        server.abort();
        drop(backend);
    }
}
