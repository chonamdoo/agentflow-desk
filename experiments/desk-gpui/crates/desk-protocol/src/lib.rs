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

pub mod bindings;
pub mod client;
pub mod config;
pub mod diff;
pub mod error;
pub mod pty;
pub mod realtime;
pub mod state;
pub mod types;

pub use bindings::{PtyBinding, PtyBindingStore};
pub use client::DeskClient;
pub use config::DeskConfig;
pub use diff::{
    DiffHunk, DiffLine, DiffLineKind, ParsedFilePatch, VirtualDiffRow, flatten_diff,
    parse_diff_file, parse_diff_result, parse_unified_patch,
};
pub use error::DeskError;
pub use pty::{
    AttachedPtyInfo, OutputOrigin, ParsedPtyFrame, PtyClient, PtyClientCommand, PtyControlFrame,
    PtyEvent, ScrollbackTracker, TERMINAL_CONTROL_PREFIX, parse_pty_text_frame,
};
pub use realtime::{RealtimeClient, RealtimeHandle, RealtimeNotice, RealtimeOptions};
pub use state::{AppliedEvent, ConnectionState, DeskState, apply_domain_event, sort_projects};
pub use types::{
    AfAttempt, AfCard, AfHoldState, AfProjectState, AfRun, AfRunLock, AfRunWaiting, AfState,
    DiffAgainst, DiffChange, DiffFile, DiffResult, DiffScope, DiffTurn, GitHubRepo, HealthResponse,
    Project, ProviderInfo, RawEventEnvelope, ResyncReason, RunnerConnectionStatus, RunnerRecord,
    RunnerState, ServerErrorInfo, Session, SessionStatus, Snapshot, WsClientMessage,
    WsServerMessage,
};
