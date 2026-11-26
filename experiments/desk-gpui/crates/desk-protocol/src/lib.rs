#![forbid(unsafe_code)]

//! Loopback-authenticated protocol and client crate for AgentFlow Desk.
//!
//! Mirrors `@codeden/contracts` without introducing a second state core:
//! - [`DeskConfig`] validates loopback hosts and bearer token formatting.
//! - [`DeskClient`] executes authenticated `GET /api/snapshot` and `POST /api/sessions/:id/diff`.
//! - [`RealtimeClient`] synchronizes `/ws` (`hello` -> `subscribe` -> `events` / `resync`).
//! - [`PtyClient`] attaches strictly to existing `/ws/pty` terminals and detaches on drop.
//! - [`PtyBindingStore`] manages optional non-secret client-side slot-to-`ptyId` bindings.
//! - [`diff`] parses unified patches into structured hunks and virtualized UI rows.

pub mod approval_outcomes;
pub mod bindings;
pub mod bot_guard;
pub mod bots;
pub mod client;
pub mod config;
pub mod diff;
pub mod discovery;
pub mod error;
pub mod genui;
pub mod inbox;
pub mod liveness;
pub mod pty;
pub mod realtime;
pub mod search;
pub mod sessions;
pub mod state;
pub mod transcript;
pub mod types;

pub use approval_outcomes::{
    ApprovalOutcome, FoldedApprovalDecision, FoldedApprovalRecord,
    contains_model_instruction_leakage,
};
pub use bindings::{PtyBinding, PtyBindingStore};
pub use bot_guard::{
    BotMemoryRecord, BotResponseStreamCleaner, DEFAULT_MAX_PROMPT_GROWTH_CHARS, LeakageFinding,
    LeakageKind, MAX_MEMORY_RECORDS_PER_TURN, MEMORY_NOTES_HEADER, MEMORY_NOTES_NOTICE,
    MemoryCategory, MemoryImportance, MemoryLifecycle, PromptBudgetVerdict, check_prompt_budget,
    clean_bot_response, detect_artifact_leakage, extract_structured_memory_records,
    format_memory_notes_reference_block, scrub_legacy_brand,
};
pub use bots::{
    BotApprovalAction, BotApprovalCard, BotApprovalDescriptor, BotApprovalExecuteRequest,
    BotCapability, BotChatMessage, BotChatSendRequest, BotChatSendResponse, BotChatWorkRef,
    BotDeliverableSummary, BotDetail, BotEphemeralSession, BotGuard, BotMemoryNote,
    BotPatchRequest, BotProviderBinding, BotProviderPreference, BotRoutineSummary, BotRunRequest,
    BotRunSummary, BotSummary, BotUsageSummary, BotVaultCredentialRef, BotsStatus,
    CreateBotRequest, WalkthroughEdge, WalkthroughGraph, WalkthroughNode, WalkthroughResponse,
};
pub use client::DeskClient;
pub use config::DeskConfig;
pub use diff::{
    DiffHunk, DiffLine, DiffLineKind, ParsedFilePatch, VirtualDiffRow, flatten_diff,
    parse_diff_file, parse_diff_result, parse_unified_patch,
};
pub use discovery::{
    DiscoveredDesk, discover_local_desk, resolve_desk_home, resolve_desk_home_with,
};
pub use error::DeskError;
pub use genui::{
    BotGenUiWsEvent, GENUI_ACTIVITY_TYPE, GENUI_ALLOWED_KINDS, GENUI_FORBIDDEN_KINDS, GenUiBlock,
    GenUiField, GenUiKind, GenUiOption, GenUiPreview, GenUiProgressItem, GenUiSubmitResponse,
    GenUiTable, GenUiToggleItem, is_forbidden_genui_kind, is_forbidden_submit_label,
    is_forbidden_title, is_secret_field_hint, parse_bot_genui_ws_event, safe_submit_label,
};
pub use inbox::{
    ApprovalDecider, ApprovalDecision, DismissInboxResponse, InboxItem, InboxItemKind,
    InboxItemStatus, InboxNotify, InboxPriority, RuntimeResponse,
};
pub use liveness::{
    BotWorkloadScope, BrokenStreamKind, NON_CODING_MAX_RECOVERY_ATTEMPTS, PROBE_INTERVAL_MS,
    QUIET_RUN_MS, QuietRunAction, QuietRunWatcher, RecoveryDecision, RecoveryEscalationReason,
    RecoveryFailureKind, RecoveryPolicy, SessionLiveness, UNANSWERED_TRIES, classify_broken_stream,
    is_broken_stream, project_bot_liveness,
};
pub use pty::{
    AttachedPtyInfo, OutputOrigin, ParsedPtyFrame, PtyClient, PtyClientCommand, PtyControlFrame,
    PtyEvent, ScrollbackTracker, TERMINAL_CONTROL_PREFIX, parse_pty_text_frame,
};
pub use realtime::{RealtimeClient, RealtimeHandle, RealtimeNotice, RealtimeOptions};
pub use search::{
    SnippetPart, TranscriptSearchHit, TranscriptSearchQuery, TranscriptSearchResponse,
    TranscriptSearchRole,
};
pub use sessions::{
    ArchiveSessionRequest, ArchiveSessionResponse, StartSessionOutcome, StartSessionRequest,
    WorkSummary, WorktreeCleanupOutcome, WorktreeCleanupStatus,
};
pub use state::{AppliedEvent, ConnectionState, DeskState, apply_domain_event, sort_projects};
pub use transcript::{
    ErrorItemFields, Item, ItemRecord, ItemStatus, NoticeItemFields, ReasoningItemFields,
    SendMessageResponse, SendMessageStatus, SessionSnapshot, TextItemFields, Thread,
    ToolCallItemFields, ToolKind, ToolOutput, TranscriptUserInput, Turn, TurnStatus,
    UserMessageFields, WhenBusy,
};
pub use types::{
    AfAttempt, AfCard, AfHoldState, AfProjectState, AfRun, AfRunLock, AfRunWaiting, AfState,
    DiffAgainst, DiffChange, DiffFile, DiffResult, DiffScope, DiffTurn, GitHubRepo, HealthResponse,
    Project, ProviderInfo, RawEventEnvelope, ResyncReason, RunnerConnectionStatus, RunnerRecord,
    RunnerState, ServerErrorInfo, Session, SessionStatus, Snapshot, WsClientMessage,
    WsServerMessage,
};
