use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::validation::truncate_utf8_bytes;
use af_desk_db::work_items::WORK_ITEM_COMPLETION_AUTHORITY;
use af_desk_db::{
    DbError, DeskDb, ERR_MCP_TERMINAL_STATUS_LOCKED, ERR_MCP_USER_CONFIRMED_FORBIDDEN,
    ERR_MCP_USER_ONLY_STATUS, ERR_WORK_ITEMS_BATCH_EMPTY, SessionRecord, SessionWorkItemRecord,
    TransitionSessionWorkItemInput, UpsertSessionWorkItemInput, WORK_ITEM_STATUS_BLOCKED,
    WORK_ITEM_STATUS_DROPPED_BY_USER, WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_VERIFIED_DONE, WORK_ITEM_USER_CONFIRMED_EVIDENCE, WorkItemActor,
};
use af_redact::{RedactedText, sha256_hex};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::RouteRequest;
use crate::http_primitives::run_db;
use crate::mcp_caller::McpCaller;
use crate::mcp_contract::ToolAnnotations;
use crate::prompt_compaction::LiveOpenItemRef;
use crate::providers::mcp_call_deadline::configured_mcp_call_limit;
use crate::providers::{SessionWorkItemsMcpAttachment, SkillTransport, SupportedProvider};
use crate::readonly_brief_mcp::TempMcpConfigFile;
use crate::routes_wave0::json_response_opts;
use crate::session_runner::CliUsageSnapshot;
use crate::session_state::SessionRuntimeState;

/// Environment variable disabling Class B work-item auto-reinjection while keeping Class A API/DB/UI active.
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
/// Header line rendered at the top of a live `[Open Work Items]` reinjection block.
pub const OPEN_WORK_ITEMS_HEADER: &str = "[Open Work Items]";
/// Strict upper bound in UTF-8 bytes for a rendered `[Open Work Items]` reinjection block.
pub const OPEN_WORK_ITEMS_MAX_BYTES: usize = 1_536;
/// Minimum prior context tokens required before treating a sharp drop as CLI auto-compaction.
pub const AUTO_COMPACT_MIN_PREV_TOKENS: i64 = 10_000;
/// Percentage ceiling (`current * 100 <= previous * 65`) used to detect a >= 35% context drop.
pub const AUTO_COMPACT_DROP_PERCENT_CEILING: i64 = 65;

pub use crate::mcp_contract::{
    MCP_TOOL_DELIVER_TO_PARENT, MCP_TOOL_REQUEST_SECRET, MCP_TOOL_WORK_ITEMS_LIST,
    MCP_TOOL_WORK_ITEMS_TRANSITION, MCP_TOOL_WORK_ITEMS_UPSERT, SECRET_REQUEST_MCP_FILE_PREFIX,
    SECRET_REQUEST_MCP_SERVER_NAME, SECRET_REQUEST_MCP_TOOLS, SECRET_REQUEST_SCHEMA_ID,
    SECRET_REQUEST_TOKEN_ENV_VAR, SESSION_WORK_ITEMS_MCP_SERVER_NAME, SESSION_WORK_ITEMS_MCP_TOOLS,
    SESSION_WORK_ITEMS_TOKEN_ENV_VAR, SIDE_CHAT_DELIVER_MCP_FILE_PREFIX,
    SIDE_CHAT_DELIVER_MCP_SERVER_NAME, SIDE_CHAT_DELIVER_MCP_TOOLS, SIDE_CHAT_DELIVER_SCHEMA_ID,
    SIDE_CHAT_DELIVER_TOKEN_ENV_VAR,
};
/// Temporary `0600` Claude `--mcp-config` filename prefix for session-scoped work items.
pub const SESSION_WORK_ITEMS_MCP_FILE_PREFIX: &str = "afdesk-work-items-mcp";
/// Canonical `mcp_tokens.role` issued for per-turn session-scoped work-item MCP access.
pub const MCP_ROLE_SESSION_WORK_ITEMS: &str = "session_work_items";
/// Deterministic error code returned when a scoped MCP token requests a different session's work items.
pub const ERR_MCP_SESSION_SCOPE_MISMATCH: &str = "mcp_session_scope_mismatch";

/// Returns `true` when `tool` is one of the 3 closed `desk_session_work_items_*` MCP tools.
pub fn is_mcp_work_items_tool(tool: &str) -> bool {
    SESSION_WORK_ITEMS_MCP_TOOLS.contains(&tool)
}

pub type ReportServerGuard = Box<dyn std::any::Any + Send + Sync>;

pub type ReportServerFuture = std::pin::Pin<
    Box<dyn std::future::Future<Output = Option<(String, ReportServerGuard)>> + Send>,
>;

/// Active per-turn session-scoped work-items MCP credentials and optional Claude config file guard.
pub struct ActiveSessionWorkItemsMcp {
    db: Arc<DeskDb>,
    token: String,
    revoked: bool,
    pub attachment: SessionWorkItemsMcpAttachment,
    _claude_config_guard: Option<TempMcpConfigFile>,
    turn_server: Option<ReportServerGuard>,
}

impl ActiveSessionWorkItemsMcp {
    /// Revokes the per-turn MCP bearer token asynchronously and drops any temporary config file.
    pub async fn close(mut self) {
        drop(self.turn_server.take());
        let db = Arc::clone(&self.db);
        let token = self.token.clone();
        if run_db(&db, move |d| d.revoke_mcp_token(&token))
            .await
            .is_ok()
        {
            self.revoked = true;
        }
    }
}

impl Drop for ActiveSessionWorkItemsMcp {
    fn drop(&mut self) {
        if !self.revoked {
            let _ = self.db.revoke_mcp_token(&self.token);
        }
    }
}

pub use crate::mcp_http::cleanup_stale_tmp_mcp_files_with_prefix;

/// Removes stale `afdesk-work-items-mcp-*.json` temporary config files left in `<data_dir>/tmp`.
pub fn cleanup_stale_session_work_items_mcp_files(data_dir: &Path) -> usize {
    cleanup_stale_tmp_mcp_files_with_prefix(data_dir, SESSION_WORK_ITEMS_MCP_FILE_PREFIX)
}

pub fn cleanup_stale_side_chat_deliver_mcp_files(data_dir: &Path) -> usize {
    cleanup_stale_tmp_mcp_files_with_prefix(data_dir, SIDE_CHAT_DELIVER_MCP_FILE_PREFIX)
}

pub fn cleanup_stale_secret_request_mcp_files(data_dir: &Path) -> usize {
    cleanup_stale_tmp_mcp_files_with_prefix(data_dir, SECRET_REQUEST_MCP_FILE_PREFIX)
}

fn random_session_mcp_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

pub(crate) async fn is_pm_work_task_session(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session_id: &str,
) -> bool {
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir)) {
        return false;
    }
    let sid = session_id.to_string();
    run_db(db, move |db| db.pm_work_task_for_session(&sid))
        .await
        .ok()
        .flatten()
        .is_some()
}

pub(crate) async fn is_open_approved_pm_work_session(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session_id: &str,
) -> bool {
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir)) {
        return false;
    }
    let sid = session_id.to_string();
    run_db(db, move |db| db.is_open_approved_pm_work_session(&sid))
        .await
        .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionMcpScope {
    WorkItems,
    Report,
    WorkItemsAndReport,
    WorkItemsAndSchedule,
    Schedule,
    WorkTask,
    SideChatDeliver,
    SecretRequest,
}

impl SessionMcpScope {
    pub(crate) async fn for_session(
        db: &Arc<DeskDb>,
        data_dir: &Path,
        session_id: &str,
        work_items: bool,
        unattended: bool,
    ) -> Option<Self> {
        if is_pm_work_task_session(db, data_dir, session_id).await {
            return Some(Self::WorkTask);
        }
        Self::resolve(work_items, unattended)
    }

    pub fn resolve(work_items: bool, unattended: bool) -> Option<Self> {
        match (
            work_items,
            unattended && !crate::mcp_schema_compat::is_class_b_off(),
        ) {
            (true, true) => Some(Self::WorkItemsAndReport),
            (true, false) => Some(Self::WorkItems),
            (false, true) => Some(Self::Report),
            (false, false) => None,
        }
    }

    pub(crate) async fn with_schedule_proposals(
        scope: Option<Self>,
        db: &Arc<DeskDb>,
        session: &SessionRecord,
    ) -> Option<Self> {
        let widened = match scope {
            None => Self::Schedule,
            Some(Self::WorkItems) => Self::WorkItemsAndSchedule,
            Some(_) => return scope,
        };
        let session = session.clone();
        match run_db(db, move |db| {
            db.with_conn(|conn| af_desk_db::session_schedules::not_allowed(conn, &session))
        })
        .await
        {
            Ok(None) => Some(widened),
            Ok(Some(_)) | Err(_) => scope,
        }
    }

    pub fn from_role(role: &str) -> Option<Self> {
        [
            Self::WorkItems,
            Self::Report,
            Self::WorkItemsAndReport,
            Self::WorkItemsAndSchedule,
            Self::Schedule,
            Self::WorkTask,
            Self::SideChatDeliver,
            Self::SecretRequest,
        ]
        .into_iter()
        .find(|scope| role.eq_ignore_ascii_case(scope.role()))
    }

    fn role(self) -> &'static str {
        match self {
            Self::WorkItems => MCP_ROLE_SESSION_WORK_ITEMS,
            Self::Report => "session_harness_report",
            Self::WorkItemsAndReport => "session_work_items_and_report",
            Self::WorkItemsAndSchedule => "session_work_items_and_schedule",
            Self::Schedule => "session_schedule",
            Self::WorkTask => "session_work_task",
            Self::SideChatDeliver => "session_side_chat_deliver",
            Self::SecretRequest => "session_secret_request",
        }
    }

    pub const fn may_propose_schedule(self) -> bool {
        matches!(self, Self::WorkItemsAndSchedule | Self::Schedule)
    }

    pub fn max_request_body_bytes(self) -> usize {
        match self {
            Self::WorkItems
            | Self::WorkItemsAndReport
            | Self::WorkItemsAndSchedule
            | Self::Schedule
            | Self::WorkTask => crate::body_limit::MCP_BODY_LIMIT_BYTES,
            Self::Report | Self::SideChatDeliver | Self::SecretRequest => {
                crate::mcp_http::MAX_REQUEST_BODY_BYTES
            }
        }
    }

    pub fn tools(self) -> Vec<&'static str> {
        let mut names = match self {
            Self::Report => Vec::new(),
            Self::WorkTask => crate::mcp_contract::SESSION_WORK_TASK_MCP_TOOLS.to_vec(),
            Self::WorkItems | Self::WorkItemsAndReport => SESSION_WORK_ITEMS_MCP_TOOLS.to_vec(),
            Self::WorkItemsAndSchedule => SESSION_WORK_ITEMS_MCP_TOOLS
                .into_iter()
                .chain([crate::mcp_contract::MCP_TOOL_PROPOSE_SCHEDULE])
                .collect(),
            Self::Schedule => vec![crate::mcp_contract::MCP_TOOL_PROPOSE_SCHEDULE],
            Self::SideChatDeliver => SIDE_CHAT_DELIVER_MCP_TOOLS.to_vec(),
            Self::SecretRequest => SECRET_REQUEST_MCP_TOOLS.to_vec(),
        };
        if self != Self::WorkItems
            && !self.may_propose_schedule()
            && self != Self::SideChatDeliver
            && self != Self::SecretRequest
            && !crate::mcp_schema_compat::is_class_b_off()
        {
            names.push(crate::harness_issue_tool::REPORT_HARNESS_ISSUE);
        }
        names
    }
}

#[cfg(feature = "test-support")]
pub async fn test_prepare_session_work_items_mcp(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    state: &Arc<SessionRuntimeState>,
    session_id: &str,
    project_id: Option<&str>,
    provider: SupportedProvider,
    scope: SessionMcpScope,
) -> Option<ActiveSessionWorkItemsMcp> {
    maybe_prepare_session_work_items_mcp(
        db, data_dir, state, session_id, project_id, provider, scope,
    )
    .await
}

fn supports_scoped_session_mcp(provider: SupportedProvider, scope: SessionMcpScope) -> bool {
    match scope {
        SessionMcpScope::WorkTask => provider.supports_session_work_tools_mcp(),
        SessionMcpScope::WorkItems
        | SessionMcpScope::Report
        | SessionMcpScope::WorkItemsAndReport
        | SessionMcpScope::WorkItemsAndSchedule
        | SessionMcpScope::Schedule
        | SessionMcpScope::SideChatDeliver
        | SessionMcpScope::SecretRequest => {
            provider.descriptor().capabilities.mcp_transport != SkillTransport::Host
                && provider.todo_tracking_capability().scoped_mcp
        }
    }
}

/// Issues a per-turn session-scoped MCP token and provider attachment when the host `/mcp` listener is active.
pub(crate) async fn maybe_prepare_session_work_items_mcp(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    state: &Arc<SessionRuntimeState>,
    session_id: &str,
    project_id: Option<&str>,
    provider: SupportedProvider,
    scope: SessionMcpScope,
) -> Option<ActiveSessionWorkItemsMcp> {
    maybe_prepare_session_work_items_mcp_for_turn(
        db,
        data_dir,
        state,
        (session_id, project_id),
        provider,
        (scope, None),
    )
    .await
}

pub(crate) async fn maybe_prepare_session_work_items_mcp_for_turn(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    state: &Arc<SessionRuntimeState>,
    (session_id, project_id): (&str, Option<&str>),
    provider: SupportedProvider,
    (scope, turn_id): (SessionMcpScope, Option<&str>),
) -> Option<ActiveSessionWorkItemsMcp> {
    if !supports_scoped_session_mcp(provider, scope) {
        return None;
    }
    let sid = session_id.trim().to_string();
    if sid.is_empty() {
        return None;
    }
    let token = random_session_mcp_token().ok()?;
    let (server_name, token_env_var, file_prefix) = match scope {
        SessionMcpScope::Report => (
            "afdesk_harness",
            SESSION_WORK_ITEMS_TOKEN_ENV_VAR,
            SESSION_WORK_ITEMS_MCP_FILE_PREFIX,
        ),
        SessionMcpScope::WorkItems
        | SessionMcpScope::WorkItemsAndReport
        | SessionMcpScope::WorkItemsAndSchedule
        | SessionMcpScope::Schedule
        | SessionMcpScope::WorkTask => (
            SESSION_WORK_ITEMS_MCP_SERVER_NAME,
            SESSION_WORK_ITEMS_TOKEN_ENV_VAR,
            SESSION_WORK_ITEMS_MCP_FILE_PREFIX,
        ),
        SessionMcpScope::SideChatDeliver => (
            SIDE_CHAT_DELIVER_MCP_SERVER_NAME,
            SIDE_CHAT_DELIVER_TOKEN_ENV_VAR,
            SIDE_CHAT_DELIVER_MCP_FILE_PREFIX,
        ),
        SessionMcpScope::SecretRequest => (
            SECRET_REQUEST_MCP_SERVER_NAME,
            SECRET_REQUEST_TOKEN_ENV_VAR,
            SECRET_REQUEST_MCP_FILE_PREFIX,
        ),
    };
    let (url, turn_server) = match scope {
        SessionMcpScope::WorkItems
        | SessionMcpScope::WorkItemsAndReport
        | SessionMcpScope::WorkItemsAndSchedule
        | SessionMcpScope::Schedule => {
            let endpoint = state.local_mcp_endpoint()?;
            let url = endpoint.trim();
            if url.is_empty() {
                return None;
            }
            (url.to_string(), None)
        }
        SessionMcpScope::Report
        | SessionMcpScope::WorkTask
        | SessionMcpScope::SideChatDeliver
        | SessionMcpScope::SecretRequest => {
            let host = Arc::clone(state.report_mcp_host.as_ref()?);
            let (url, server) = host
                .start_report_server(Arc::clone(db), token.clone(), scope)
                .await?;
            (url, Some(server))
        }
    };
    let tok_issue = token.clone();
    let sid_issue = sid.clone();
    let pid_issue = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let turn_issue = turn_id.map(ToOwned::to_owned);
    run_db(db, move |d| {
        if scope == SessionMcpScope::WorkTask
            && let Some(turn_id) = turn_issue.as_deref()
        {
            d.issue_mcp_token_if_turn_active(
                &tok_issue,
                scope.role(),
                &sid_issue,
                pid_issue.as_deref(),
                turn_id,
            )
        } else {
            d.issue_mcp_token(&tok_issue, scope.role(), &sid_issue, pid_issue.as_deref())
                .map(Some)
        }
    })
    .await
    .ok()??;

    let claude_config_guard = match provider.descriptor().capabilities.mcp_transport {
        SkillTransport::StdioConfig => {
            let tmp_dir = data_dir.join("tmp");
            let call_limit = match scope {
                SessionMcpScope::SecretRequest => configured_mcp_call_limit(provider),
                SessionMcpScope::WorkItems
                | SessionMcpScope::Report
                | SessionMcpScope::WorkItemsAndReport
                | SessionMcpScope::WorkItemsAndSchedule
                | SessionMcpScope::Schedule
                | SessionMcpScope::WorkTask
                | SessionMcpScope::SideChatDeliver => None,
            };
            match TempMcpConfigFile::create_with_call_limit(
                &tmp_dir,
                file_prefix,
                server_name,
                (&url, &token),
                call_limit,
            ) {
                Ok(guard) => Some(guard),
                Err(_) => {
                    let tok_revoke = token.clone();
                    let _ = run_db(db, move |d| d.revoke_mcp_token(&tok_revoke)).await;
                    return None;
                }
            }
        }
        SkillTransport::Host | SkillTransport::Stdio | SkillTransport::SandboxedStdio => None,
    };
    let mcp_config_path = claude_config_guard
        .as_ref()
        .map(|guard| guard.path().to_path_buf());
    let attachment = SessionWorkItemsMcpAttachment {
        url,
        token: token.clone(),
        server_name: server_name.to_owned(),
        token_env_var: token_env_var.to_string(),
        allowed_tool_names: scope
            .tools()
            .iter()
            .map(|name| (*name).to_string())
            .collect(),
        mcp_config_path,
    };
    Some(ActiveSessionWorkItemsMcp {
        db: Arc::clone(db),
        token,
        revoked: false,
        attachment,
        _claude_config_guard: claude_config_guard,
        turn_server,
    })
}

const COMPACT_PENDING_FLAG_PREFIX: &str = "work_items_compact_pending:";
const MAX_DELIVERY_CACHE_ENTRIES: usize = 512;

/// Turn-level signals determining whether Class B live work-item reinjection should run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkItemReinjectionContext {
    pub is_compacted_turn: bool,
    pub is_reseed_turn: bool,
    pub auto_compaction_detected: bool,
    pub digest_changed_or_unseen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveredWorkItemsEntry {
    resume_token: String,
    block_sha256: String,
    last_used_seq: u64,
}

#[derive(Debug, Default)]
struct WorkItemsDeliveryCache {
    next_seq: u64,
    entries: HashMap<String, DeliveredWorkItemsEntry>,
}

impl WorkItemsDeliveryCache {
    fn is_digest_changed_or_unseen(
        &self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: &str,
    ) -> bool {
        let Some(norm_resume) = normalize_resume_token(resume_token) else {
            return true;
        };
        let Some(entry) = self.entries.get(session_id) else {
            return true;
        };
        entry.resume_token != norm_resume || entry.block_sha256 != block_sha256
    }

    fn record_delivered(
        &mut self,
        session_id: &str,
        resume_token: Option<&str>,
        block_sha256: Option<&str>,
    ) {
        let (Some(norm_resume), Some(digest)) =
            (normalize_resume_token(resume_token), block_sha256)
        else {
            self.entries.remove(session_id);
            return;
        };
        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        if !self.entries.contains_key(session_id)
            && self.entries.len() >= MAX_DELIVERY_CACHE_ENTRIES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used_seq)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(
            session_id.to_string(),
            DeliveredWorkItemsEntry {
                resume_token: norm_resume,
                block_sha256: digest.to_string(),
                last_used_seq: seq,
            },
        );
    }

    fn invalidate(&mut self, session_id: &str) {
        self.entries.remove(session_id);
    }
}

fn delivery_cache() -> &'static Mutex<WorkItemsDeliveryCache> {
    static CACHE: OnceLock<Mutex<WorkItemsDeliveryCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(WorkItemsDeliveryCache::default()))
}

fn normalize_resume_token(token: Option<&str>) -> Option<String> {
    token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Deferred Class B delivery receipt committed only after a session turn completes cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWorkItemsDelivery {
    session_id: String,
    block_sha256: Option<String>,
}

impl PendingWorkItemsDelivery {
    /// Commits the rendered `[Open Work Items]` digest for `(session_id, resume_token)` after turn success.
    pub fn commit_delivered(self, delivered_resume_token: Option<&str>) {
        if is_class_b_work_items_disabled() {
            return;
        }
        if let Ok(mut guard) = delivery_cache().lock() {
            guard.record_delivered(
                &self.session_id,
                delivered_resume_token,
                self.block_sha256.as_deref(),
            );
        }
    }
}

/// Clears any cached `[Open Work Items]` delivery digest for `session_id`.
pub fn invalidate_session_work_items_delivery(session_id: &str) {
    if let Ok(mut guard) = delivery_cache().lock() {
        guard.invalidate(session_id);
    }
}

/// Returns true when `raw` matches the canonical Class B disable toggle (`"1"`).
pub fn is_class_b_work_items_disabled_value(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

/// Returns true when `AFDESK_B_OFF=1` is active, disabling Class B automatic reinjection and `desk_flags` I/O.
pub fn is_class_b_work_items_disabled() -> bool {
    is_class_b_work_items_disabled_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

/// Returns true when `current_tokens` dropped by at least 35% from a non-trivial `previous_tokens` context.
pub fn detect_context_token_drop(previous_tokens: i64, current_tokens: i64) -> bool {
    previous_tokens >= AUTO_COMPACT_MIN_PREV_TOKENS
        && current_tokens > 0
        && current_tokens.saturating_mul(100)
            <= previous_tokens.saturating_mul(AUTO_COMPACT_DROP_PERCENT_CEILING)
}

/// Evaluates whether a turn should receive a live `[Open Work Items]` block under the Class B toggle.
pub fn should_reinject_open_work_items_with_flag(
    class_b_disabled: bool,
    open_item_count: usize,
    ctx: WorkItemReinjectionContext,
) -> bool {
    if class_b_disabled || open_item_count == 0 {
        return false;
    }
    ctx.is_compacted_turn
        || ctx.is_reseed_turn
        || ctx.auto_compaction_detected
        || ctx.digest_changed_or_unseen
}

/// Evaluates whether a turn should receive a live `[Open Work Items]` block reading `AFDESK_B_OFF`.
pub fn should_reinject_open_work_items(
    open_item_count: usize,
    ctx: WorkItemReinjectionContext,
) -> bool {
    should_reinject_open_work_items_with_flag(
        is_class_b_work_items_disabled(),
        open_item_count,
        ctx,
    )
}

fn open_status_priority_rank(status: &str) -> u8 {
    match status {
        WORK_ITEM_STATUS_IN_PROGRESS => 0,
        WORK_ITEM_STATUS_BLOCKED => 1,
        WORK_ITEM_STATUS_OPEN => 2,
        _ => 3,
    }
}

fn omitted_items_footer(omitted: usize) -> String {
    format!("\n... (+{omitted} more open work items)")
}

fn rendered_lines_total_bytes(lines: &[String]) -> usize {
    OPEN_WORK_ITEMS_HEADER.len() + lines.iter().map(|line| 1 + line.len()).sum::<usize>()
}

fn sanitize_single_line_meta(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_work_item_reinjection_line(item: &SessionWorkItemRecord) -> String {
    let base = LiveOpenItemRef::WorkItem {
        id: item.id.clone(),
        origin_turn_seq: item.origin_turn_seq,
        status: item.status.clone(),
        title: item.title.clone(),
        verbatim_constraint: item.verbatim_constraint.clone(),
    }
    .render_line();
    let mut line = base;
    if let Some(assignee) = item
        .assignee
        .as_deref()
        .map(sanitize_single_line_meta)
        .filter(|s| !s.is_empty())
    {
        line.push_str(" | assignee=");
        line.push_str(&assignee);
    }
    if !item.depends_on.is_empty() {
        line.push_str(" | depends_on=");
        line.push_str(&item.depends_on.join(","));
    }
    RedactedText::redact(&line).into_inner()
}

/// Renders a live, deterministic `[Open Work Items]` block strictly bounded to `<= 1,536` UTF-8 bytes.
pub fn render_open_work_items_block(items: &[SessionWorkItemRecord]) -> Option<String> {
    let mut open_items: Vec<&SessionWorkItemRecord> = items
        .iter()
        .filter(|item| item.is_open_for_reinjection())
        .collect();
    if open_items.is_empty() {
        return None;
    }
    open_items.sort_by_key(|item| open_status_priority_rank(&item.status));
    let rendered_lines: Vec<String> = open_items
        .iter()
        .map(|item| render_work_item_reinjection_line(item))
        .collect();

    if rendered_lines_total_bytes(&rendered_lines) <= OPEN_WORK_ITEMS_MAX_BYTES {
        let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
        for line in &rendered_lines {
            out.push('\n');
            out.push_str(line);
        }
        debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        return Some(out);
    }

    if rendered_lines.len() == 1 {
        let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
        let budget = OPEN_WORK_ITEMS_MAX_BYTES.saturating_sub(out.len() + 1);
        if budget > 0 {
            out.push('\n');
            out.push_str(truncate_utf8_bytes(&rendered_lines[0], budget));
        }
        debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        return Some(out);
    }

    let total = rendered_lines.len();
    let mut kept: Vec<String> = Vec::new();
    let mut current_bytes = OPEN_WORK_ITEMS_HEADER.len();
    for line in &rendered_lines {
        let next_bytes = current_bytes + 1 + line.len();
        if next_bytes <= OPEN_WORK_ITEMS_MAX_BYTES {
            kept.push(line.clone());
            current_bytes = next_bytes;
        } else {
            break;
        }
    }

    while kept.len() > 1 {
        let footer = omitted_items_footer(total - kept.len());
        if rendered_lines_total_bytes(&kept) + footer.len() <= OPEN_WORK_ITEMS_MAX_BYTES {
            break;
        }
        kept.pop();
    }

    let footer_for_one = omitted_items_footer(total.saturating_sub(1));
    if kept.is_empty()
        || (kept.len() == 1
            && rendered_lines_total_bytes(&kept) + footer_for_one.len() > OPEN_WORK_ITEMS_MAX_BYTES)
    {
        let budget = OPEN_WORK_ITEMS_MAX_BYTES
            .saturating_sub(OPEN_WORK_ITEMS_HEADER.len() + 1 + footer_for_one.len());
        kept.clear();
        if budget > 0 {
            kept.push(truncate_utf8_bytes(&rendered_lines[0], budget).to_string());
        }
    }

    let omitted = total.saturating_sub(kept.len());
    let mut out = String::from(OPEN_WORK_ITEMS_HEADER);
    for line in &kept {
        out.push('\n');
        out.push_str(line);
    }
    if omitted > 0 {
        out.push_str(&omitted_items_footer(omitted));
    }
    debug_assert!(out.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
    Some(out)
}

fn compact_pending_flag_key(session_id: &str) -> String {
    format!("{COMPACT_PENDING_FLAG_PREFIX}{session_id}")
}

fn mark_session_compacted_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    reason: &str,
) {
    if class_b_disabled {
        return;
    }
    invalidate_session_work_items_delivery(session_id);
    crate::session_todos_fallback::invalidate_active_ai_plan_delivery(session_id);
    let key = compact_pending_flag_key(session_id);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let _ = db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, reason, now_ms],
        )?;
        Ok(())
    });
}

/// Persists a pending compaction/auto-compaction marker for `session_id` so the next turn reinjects live open items.
pub fn mark_session_compacted(db: &DeskDb, session_id: &str, reason: &str) {
    mark_session_compacted_with_flag(is_class_b_work_items_disabled(), db, session_id, reason);
}

/// Checks whether a manual `/compact` or CLI auto-compaction marker is pending for `session_id`.
pub fn has_session_compaction_pending(db: &DeskDb, session_id: &str) -> bool {
    if is_class_b_work_items_disabled() {
        return false;
    }
    let key = compact_pending_flag_key(session_id);
    db.with_conn(|conn| {
        let row: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(row.is_some())
    })
    .unwrap_or(false)
}

/// Clears any pending compaction marker for `session_id` once a turn completes cleanly.
pub fn clear_session_compaction_pending(db: &DeskDb, session_id: &str) {
    if is_class_b_work_items_disabled() {
        return;
    }
    let key = compact_pending_flag_key(session_id);
    let _ = db.with_conn(|conn| {
        conn.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
        Ok(())
    });
}

fn observe_turn_compaction_signals_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    prev_last_context_tokens: Option<i64>,
    usage: Option<&CliUsageSnapshot>,
) -> Option<&'static str> {
    if class_b_disabled {
        return None;
    }
    clear_session_compaction_pending(db, session_id);
    let snapshot = usage?;
    let detected_reason = if snapshot.compact_boundary_seen() {
        Some("compact_boundary")
    } else if let (Some(prev), Some(cur)) =
        (prev_last_context_tokens, snapshot.last_context_tokens())
        && detect_context_token_drop(prev, cur)
    {
        Some("context_token_drop")
    } else if let (Some(peak), Some(cur)) = (
        snapshot.peak_context_tokens(),
        snapshot.last_context_tokens(),
    ) && detect_context_token_drop(peak, cur)
    {
        Some("intra_turn_context_drop")
    } else {
        None
    };

    if let Some(reason) = detected_reason {
        mark_session_compacted_with_flag(false, db, session_id, reason);
    }
    detected_reason
}

/// Detects CLI auto-compaction from explicit `compact_boundary` stream events or sharp `last_context_tokens` drops.
pub fn observe_turn_compaction_signals(
    db: &DeskDb,
    session_id: &str,
    prev_last_context_tokens: Option<i64>,
    usage: Option<&CliUsageSnapshot>,
) -> Option<&'static str> {
    observe_turn_compaction_signals_with_flag(
        is_class_b_work_items_disabled(),
        db,
        session_id,
        prev_last_context_tokens,
        usage,
    )
}

fn observe_non_success_turn_compaction_with_flag(
    class_b_disabled: bool,
    db: &DeskDb,
    session_id: &str,
    usage: Option<&CliUsageSnapshot>,
) -> bool {
    if class_b_disabled {
        return false;
    }
    if usage.is_some_and(CliUsageSnapshot::compact_boundary_seen) {
        mark_session_compacted_with_flag(false, db, session_id, "compact_boundary");
        return true;
    }
    false
}

/// Persists a pending compaction marker when a failed or interrupted turn still observed `compact_boundary`.
pub fn observe_non_success_turn_compaction(
    db: &DeskDb,
    session_id: &str,
    usage: Option<&CliUsageSnapshot>,
) -> bool {
    observe_non_success_turn_compaction_with_flag(
        is_class_b_work_items_disabled(),
        db,
        session_id,
        usage,
    )
}

/// Single Class B entry point invoked by `session_runner` to build the live `[Open Work Items]` prompt prefix and deferred receipt.
pub async fn build_open_work_items_block(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    is_compacted_turn: bool,
    is_reseed_turn: bool,
) -> (Option<String>, Option<PendingWorkItemsDelivery>) {
    if is_class_b_work_items_disabled() {
        return (None, None);
    }
    let sid = session.id.clone();
    let Ok((open_items, auto_compaction_detected)) = run_db(db, move |d| {
        let items = d.list_open_session_work_items(&sid)?;
        let pending = has_session_compaction_pending(d, &sid);
        Ok((items, pending))
    })
    .await
    else {
        return (None, None);
    };

    let Some(block) = render_open_work_items_block(&open_items) else {
        return (
            None,
            Some(PendingWorkItemsDelivery {
                session_id: session.id.clone(),
                block_sha256: None,
            }),
        );
    };

    let block_sha256 = sha256_hex(block.as_bytes());
    let digest_changed_or_unseen = delivery_cache().lock().ok().is_none_or(|guard| {
        guard.is_digest_changed_or_unseen(
            &session.id,
            session.resume_token.as_deref(),
            &block_sha256,
        )
    });
    let ctx = WorkItemReinjectionContext {
        is_compacted_turn,
        is_reseed_turn,
        auto_compaction_detected,
        digest_changed_or_unseen,
    };
    let delivery = PendingWorkItemsDelivery {
        session_id: session.id.clone(),
        block_sha256: Some(block_sha256),
    };
    if !should_reinject_open_work_items(open_items.len(), ctx) {
        return (None, Some(delivery));
    }
    (Some(block), Some(delivery))
}

/// Prepends a rendered `[Open Work Items]` block to a user prompt without altering static system instructions.
pub fn prepend_open_work_items_block(prompt: &str, work_items_block: Option<&str>) -> String {
    match work_items_block
        .map(str::trim)
        .filter(|block| !block.is_empty())
    {
        Some(block) if prompt.trim().is_empty() => block.to_string(),
        Some(block) => format!("{block}\n\n{prompt}"),
        None => prompt.to_string(),
    }
}

fn require_json_object(body: &Value) -> Result<(), DbError> {
    if body.is_object() {
        Ok(())
    } else {
        Err(DbError::InvalidInput {
            code: "invalid_work_item_payload",
            message: "Work item payload must be a JSON object".to_string(),
        })
    }
}

fn parse_optional_string_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<String>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::String(s) => Ok(Some(s.clone())),
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be a string"),
                }),
            };
        }
    }
    Ok(None)
}

fn parse_optional_non_null_string_field(
    body: &Value,
    key: &str,
    code: &'static str,
    field_label: &str,
) -> Result<Option<String>, DbError> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(DbError::InvalidInput {
            code,
            message: format!("{field_label} must be a non-null string"),
        }),
    }
}

fn parse_nullable_string_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<Option<String>>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(Some(None)),
                Value::String(s) => Ok(Some(Some(s.clone()))),
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be a string or null"),
                }),
            };
        }
    }
    Ok(None)
}

fn parse_optional_i64_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<i64>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(None),
                other => other
                    .as_i64()
                    .map(Some)
                    .ok_or_else(|| DbError::InvalidInput {
                        code,
                        message: format!("{field_label} must be an integer"),
                    }),
            };
        }
    }
    Ok(None)
}

fn parse_optional_bool_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<bool>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::Bool(b) => Ok(Some(*b)),
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be a boolean"),
                }),
            };
        }
    }
    Ok(None)
}

fn parse_optional_string_array_field(
    body: &Value,
    keys: &[&str],
    code: &'static str,
    field_label: &str,
) -> Result<Option<Vec<String>>, DbError> {
    for key in keys {
        if let Some(val) = body.get(*key) {
            return match val {
                Value::Null => Ok(None),
                Value::Array(arr) => {
                    let mut out = Vec::with_capacity(arr.len());
                    for entry in arr {
                        let Some(s) = entry.as_str() else {
                            return Err(DbError::InvalidInput {
                                code,
                                message: format!("{field_label} entries must be strings"),
                            });
                        };
                        out.push(s.to_string());
                    }
                    Ok(Some(out))
                }
                _ => Err(DbError::InvalidInput {
                    code,
                    message: format!("{field_label} must be an array of strings"),
                }),
            };
        }
    }
    Ok(None)
}

/// Parsed single-item or atomic batch work-item upsert payload.
#[derive(Debug, Clone)]
pub enum UpsertWorkItemsPayload {
    Single(Box<UpsertSessionWorkItemInput>),
    Batch(Vec<UpsertSessionWorkItemInput>),
}

const BATCH_CONFLICTING_SINGLE_ITEM_KEYS: [&str; 23] = [
    "title",
    "id",
    "itemId",
    "item_id",
    "projectId",
    "project_id",
    "status",
    "assignee",
    "dependsOn",
    "depends_on",
    "verbatimConstraint",
    "verbatim_constraint",
    "originTurnSeq",
    "origin_turn_seq",
    "evidenceRef",
    "evidence_ref",
    "expectedRevision",
    "expected_revision",
    "pinned",
    "humanProtected",
    "human_protected",
    "aiEditAllowed",
    "ai_edit_allowed",
];

fn parse_batch_idempotency_key(body: &Value) -> Result<Option<String>, DbError> {
    parse_optional_string_field(
        body,
        &["idempotencyKey", "idempotency_key"],
        "invalid_idempotency_key",
        "idempotencyKey",
    )
}

/// Parses either a single work-item object or `{ items: [...] }` batch payload with strict type validation.
pub fn parse_upsert_work_items_payload(body: &Value) -> Result<UpsertWorkItemsPayload, DbError> {
    require_json_object(body)?;
    match body.get("items") {
        Some(Value::Array(arr)) => {
            if let Some(conflict) = BATCH_CONFLICTING_SINGLE_ITEM_KEYS
                .iter()
                .find(|key| body.get(**key).is_some_and(|v| !v.is_null()))
            {
                return Err(DbError::InvalidInput {
                    code: "invalid_work_items_batch",
                    message: format!(
                        "batch items payload cannot be combined with top-level single-item field '{conflict}'"
                    ),
                });
            }
            if arr.is_empty() {
                return Err(DbError::InvalidInput {
                    code: ERR_WORK_ITEMS_BATCH_EMPTY,
                    message: "items must be a non-empty array".to_string(),
                });
            }
            let mut inputs = Vec::with_capacity(arr.len());
            for (idx, entry) in arr.iter().enumerate() {
                if let Some(obj) = entry.as_object()
                    && (obj.get("idempotencyKey").is_some_and(|v| !v.is_null())
                        || obj.get("idempotency_key").is_some_and(|v| !v.is_null()))
                {
                    return Err(DbError::InvalidInput {
                        code: "invalid_work_items_batch",
                        message: format!(
                            "items[{idx}] cannot declare per-item idempotencyKey; specify top-level idempotencyKey for batch requests"
                        ),
                    });
                }
                inputs.push(parse_upsert_work_item_input(entry)?);
            }
            Ok(UpsertWorkItemsPayload::Batch(inputs))
        }
        Some(Value::Null) | None => Ok(UpsertWorkItemsPayload::Single(Box::new(
            parse_upsert_work_item_input(body)?,
        ))),
        Some(_) => Err(DbError::InvalidInput {
            code: "invalid_work_items_batch",
            message: "items must be an array of work item objects".to_string(),
        }),
    }
}

/// Parses a JSON payload for REST or MCP work-item creation/upsert with strict type validation.
pub fn parse_upsert_work_item_input(body: &Value) -> Result<UpsertSessionWorkItemInput, DbError> {
    require_json_object(body)?;
    let title = parse_optional_string_field(body, &["title"], "invalid_work_item_title", "title")?
        .unwrap_or_default();
    let origin_turn_seq = parse_optional_i64_field(
        body,
        &["originTurnSeq", "origin_turn_seq"],
        "invalid_origin_turn_seq",
        "originTurnSeq",
    )?;
    let expected_revision = parse_optional_i64_field(
        body,
        &["expectedRevision", "expected_revision"],
        "invalid_expected_revision",
        "expectedRevision",
    )?;
    Ok(UpsertSessionWorkItemInput {
        id: parse_optional_string_field(
            body,
            &["id", "itemId", "item_id"],
            "invalid_work_item_id",
            "id",
        )?,
        project_id: parse_optional_string_field(
            body,
            &["projectId", "project_id"],
            "invalid_project_id",
            "projectId",
        )?,
        origin_turn_seq,
        title,
        assignee: parse_nullable_string_field(
            body,
            &["assignee"],
            "invalid_work_item_assignee",
            "assignee",
        )?,
        depends_on: parse_optional_string_array_field(
            body,
            &["dependsOn", "depends_on"],
            "invalid_work_item_dependency",
            "dependsOn",
        )?,
        verbatim_constraint: parse_optional_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
            "invalid_work_item_constraint",
            "verbatimConstraint",
        )?,
        status: parse_optional_string_field(
            body,
            &["status"],
            "invalid_work_item_status",
            "status",
        )?,
        evidence_ref: parse_optional_string_field(
            body,
            &["evidenceRef", "evidence_ref"],
            "invalid_work_item_evidence",
            "evidenceRef",
        )?,
        expected_revision,
        idempotency_key: parse_optional_string_field(
            body,
            &["idempotencyKey", "idempotency_key"],
            "invalid_idempotency_key",
            "idempotencyKey",
        )?,
        pinned: parse_optional_bool_field(body, &["pinned"], "invalid_pinned", "pinned")?,
        human_protected: parse_optional_bool_field(
            body,
            &["humanProtected", "human_protected"],
            "invalid_human_protected",
            "humanProtected",
        )?,
        ai_edit_allowed: parse_optional_bool_field(
            body,
            &["aiEditAllowed", "ai_edit_allowed"],
            "invalid_ai_edit_allowed",
            "aiEditAllowed",
        )?,
        actor: WorkItemActor::UserHost,
    })
}

/// Parses a JSON payload for REST or MCP work-item status transition with strict type validation.
pub fn parse_transition_work_item_input(
    body: &Value,
) -> Result<TransitionSessionWorkItemInput, DbError> {
    require_json_object(body)?;
    Ok(TransitionSessionWorkItemInput {
        status: parse_optional_string_field(
            body,
            &["status"],
            "invalid_work_item_status",
            "status",
        )?,
        evidence_ref: parse_nullable_string_field(
            body,
            &["evidenceRef", "evidence_ref"],
            "invalid_work_item_evidence",
            "evidenceRef",
        )?,
        done_evidence: None,
        title: parse_optional_string_field(body, &["title"], "invalid_work_item_title", "title")?,
        assignee: parse_nullable_string_field(
            body,
            &["assignee"],
            "invalid_work_item_assignee",
            "assignee",
        )?,
        depends_on: parse_optional_string_array_field(
            body,
            &["dependsOn", "depends_on"],
            "invalid_work_item_dependency",
            "dependsOn",
        )?,
        verbatim_constraint: parse_nullable_string_field(
            body,
            &["verbatimConstraint", "verbatim_constraint"],
            "invalid_work_item_constraint",
            "verbatimConstraint",
        )?,
        expected_revision: parse_optional_i64_field(
            body,
            &["expectedRevision", "expected_revision"],
            "invalid_expected_revision",
            "expectedRevision",
        )?,
        idempotency_key: parse_optional_string_field(
            body,
            &["idempotencyKey", "idempotency_key"],
            "invalid_idempotency_key",
            "idempotencyKey",
        )?,
        allow_reopen: parse_optional_bool_field(
            body,
            &["allowReopen", "allow_reopen"],
            "invalid_allow_reopen",
            "allowReopen",
        )?,
        pinned: parse_optional_bool_field(body, &["pinned"], "invalid_pinned", "pinned")?,
        human_protected: parse_optional_bool_field(
            body,
            &["humanProtected", "human_protected"],
            "invalid_human_protected",
            "humanProtected",
        )?,
        ai_edit_allowed: parse_optional_bool_field(
            body,
            &["aiEditAllowed", "ai_edit_allowed"],
            "invalid_ai_edit_allowed",
            "aiEditAllowed",
        )?,
        actor: WorkItemActor::UserHost,
    })
}

/// Handles `GET/POST /api/sessions/:id/work-items`, `GET /api/sessions/:id/work-items/history`, `GET /api/sessions/:id/work-items/:item_id/history`, and `PATCH /api/sessions/:id/work-items/:item_id`.
pub async fn handle_session_work_items_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &RouteRequest<'_>,
) -> Option<Response<Full<Bytes>>> {
    if action == "work-items" {
        if *method == Method::GET {
            let sid_read = sid.clone();
            let res = run_db(ctx.db, move |db| {
                db.list_session_work_items_with_protections(&sid_read)
            })
            .await;
            return Some(match res {
                Ok((items, protections)) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "sessionId": sid,
                        "workItems": items,
                        "protections": protections,
                        "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                        "isRunDoneTruth": false,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => ctx.db_error(err),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let batch_idempotency_key = match parse_batch_idempotency_key(&body) {
                Ok(k) => k,
                Err(err) => return Some(ctx.db_error(err)),
            };
            let payload = match parse_upsert_work_items_payload(&body) {
                Ok(parsed) => parsed,
                Err(err) => return Some(ctx.db_error(err)),
            };
            match payload {
                UpsertWorkItemsPayload::Single(input) => {
                    let sid_write = sid.clone();
                    let res = run_db(ctx.db, move |db| {
                        db.upsert_session_work_item_with_list(&sid_write, *input)
                    })
                    .await;
                    if let Ok((ref outcome, _, _)) = res
                        && !outcome.deduplicated
                    {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    }
                    return Some(match res {
                        Ok((outcome, work_items, protections)) => {
                            let status = if outcome.created && !outcome.deduplicated {
                                StatusCode::CREATED
                            } else {
                                StatusCode::OK
                            };
                            json_response_opts(
                                status,
                                &json!({
                                    "sessionId": sid,
                                    "workItem": outcome.item,
                                    "protection": outcome.protection,
                                    "workItems": work_items,
                                    "protections": protections,
                                    "seq": outcome.seq,
                                    "deduplicated": outcome.deduplicated,
                                    "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                                    "isRunDoneTruth": false,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => ctx.db_error(err),
                    });
                }
                UpsertWorkItemsPayload::Batch(inputs) => {
                    let sid_write = sid.clone();
                    let res = run_db(ctx.db, move |db| {
                        db.upsert_session_work_items_batch_with_list(
                            &sid_write,
                            inputs,
                            batch_idempotency_key.as_deref(),
                        )
                    })
                    .await;
                    if let Ok((ref batch, _, _)) = res
                        && !batch.deduplicated
                    {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    }
                    return Some(match res {
                        Ok((batch, work_items, protections)) => {
                            let item_protections = batch.protections;
                            let outcomes = batch.outcomes;
                            let created_count = outcomes.iter().filter(|o| o.created).count();
                            let updated_count = outcomes.len().saturating_sub(created_count);
                            let last_seq = outcomes.last().map(|o| o.seq).unwrap_or(0);
                            let items: Vec<&SessionWorkItemRecord> =
                                outcomes.iter().map(|o| &o.item).collect();
                            let status = if created_count > 0 && !batch.deduplicated {
                                StatusCode::CREATED
                            } else {
                                StatusCode::OK
                            };
                            json_response_opts(
                                status,
                                &json!({
                                    "sessionId": sid,
                                    "createdCount": created_count,
                                    "updatedCount": updated_count,
                                    "items": items,
                                    "itemProtections": item_protections,
                                    "workItems": work_items,
                                    "protections": protections,
                                    "seq": last_seq,
                                    "deduplicated": batch.deduplicated,
                                    "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                                    "isRunDoneTruth": false,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => ctx.db_error(err),
                    });
                }
            }
        }
        return None;
    }

    if action == "work-items/history" && *method == Method::GET {
        let sid_read = sid.clone();
        let res = run_db(ctx.db, move |db| {
            db.list_session_work_item_history(&sid_read, None)
        })
        .await;
        return Some(match res {
            Ok(history) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "history": history,
                    "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                    "isRunDoneTruth": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => ctx.db_error(err),
        });
    }

    if let Some(rest) = action.strip_prefix("work-items/")
        && let Some(raw_item_id) = rest.strip_suffix("/history")
        && !raw_item_id.is_empty()
        && !raw_item_id.contains('/')
        && *method == Method::GET
    {
        let decoded_item_id = crate::auth::try_decode_uri_component(raw_item_id);
        let sid_read = sid.clone();
        let iid = decoded_item_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.get_session_work_item_detail_with_history(&sid_read, &iid)
        })
        .await;
        return Some(match res {
            Ok((item, protection, history)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "workItemId": decoded_item_id,
                    "workItem": item,
                    "protection": protection,
                    "history": history,
                    "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                    "isRunDoneTruth": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => ctx.db_error(err),
        });
    }

    if let Some(raw_item_id) = action.strip_prefix("work-items/")
        && !raw_item_id.is_empty()
        && !raw_item_id.contains('/')
        && *method == Method::PATCH
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let input = match parse_transition_work_item_input(&body) {
            Ok(inp) => inp,
            Err(err) => return Some(ctx.db_error(err)),
        };
        let sid_write = sid.clone();
        let iid = crate::auth::try_decode_uri_component(raw_item_id);
        let res = run_db(ctx.db, move |db| {
            db.transition_session_work_item_with_list(&sid_write, &iid, input)
        })
        .await;
        if let Ok((ref outcome, _, _)) = res
            && !outcome.deduplicated
        {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(match res {
            Ok((outcome, work_items, protections)) => json_response_opts(
                StatusCode::OK,
                &json!({
                    "sessionId": sid,
                    "workItem": outcome.item,
                    "protection": outcome.protection,
                    "workItems": work_items,
                    "protections": protections,
                    "seq": outcome.seq,
                    "deduplicated": outcome.deduplicated,
                    "completionAuthority": WORK_ITEM_COMPLETION_AUTHORITY,
                    "isRunDoneTruth": false,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => ctx.db_error(err),
        });
    }

    None
}

fn work_item_record_output_schema(nullable: bool) -> Value {
    let type_decl = if nullable {
        json!(["object", "null"])
    } else {
        json!("object")
    };
    json!({
        "type": type_decl,
        "properties": {
            "id": { "type": "string" },
            "sessionId": { "type": "string" },
            "projectId": { "type": ["string", "null"] },
            "originTurnSeq": { "type": "integer", "minimum": 0 },
            "title": { "type": "string" },
            "assignee": { "type": ["string", "null"] },
            "dependsOn": {
                "type": "array",
                "items": { "type": "string" }
            },
            "verbatimConstraint": { "type": ["string", "null"] },
            "status": {
                "type": "string",
                "enum": [
                    "open",
                    "in_progress",
                    "blocked",
                    "verified_done",
                    "dropped_by_user"
                ]
            },
            "evidenceRef": { "type": ["string", "null"] },
            "doneReport": {
                "type": ["object", "null"],
                "properties": {
                    "evidence": { "type": "string" },
                    "reportedAt": { "type": "string" }
                },
                "required": ["evidence", "reportedAt"],
                "additionalProperties": false
            },
            "revision": { "type": "integer", "minimum": 1 },
            "createdAt": { "type": "string" },
            "updatedAt": { "type": "string" }
        },
        "required": [
            "id",
            "sessionId",
            "projectId",
            "originTurnSeq",
            "title",
            "assignee",
            "dependsOn",
            "verbatimConstraint",
            "status",
            "evidenceRef",
            "doneReport",
            "revision",
            "createdAt",
            "updatedAt"
        ],
        "additionalProperties": false
    })
}

/// Returns MCP tool descriptors for `desk_session_work_items_{list,upsert,transition}`.
pub fn mcp_work_item_tool_descriptors() -> Vec<Value> {
    let session_id_prop = json!({
        "type": "string",
        "description": "Target session ID. Optional when called with a session-scoped token (omitted automatically uses the current bound session)."
    });
    let item_schema = json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "originTurnSeq": { "type": "integer", "minimum": 0 },
            "title": { "type": "string" },
            "assignee": { "type": "string" },
            "dependsOn": {
                "type": "array",
                "items": { "type": "string" }
            },
            "verbatimConstraint": { "type": "string" },
            "status": {
                "type": "string",
                "enum": ["open", "in_progress", "blocked"]
            },
            "expectedRevision": {
                "type": "integer",
                "minimum": 0,
                "description": "Required as 0 when creating with a caller-chosen id, and as the current revision when updating an existing item. Optional (or 0) when the server assigns the id."
            }
        },
        "required": ["title"],
        "additionalProperties": false
    });
    let record_schema = work_item_record_output_schema(false);
    let nullable_record_schema = work_item_record_output_schema(true);
    let list_annotations = ToolAnnotations::read_only().to_json();
    let upsert_annotations = ToolAnnotations::local_write(false).to_json();
    let transition_annotations = ToolAnnotations::local_write(false).to_json();
    vec![
        json!({
            "name": MCP_TOOL_WORK_ITEMS_LIST,
            "description": "List persistent work items for the session ordered with in_progress, blocked, then open items first. Omitting sessionId automatically uses the current bound session.",
            "annotations": list_annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": session_id_prop
                },
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "workItems": {
                        "type": "array",
                        "items": record_schema
                    }
                },
                "required": ["sessionId", "workItems"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": MCP_TOOL_WORK_ITEMS_UPSERT,
            "description": "Create or update one persistent work item (top-level title/...) or an atomic batch (items: [...]) for the session. Do NOT call this for single simple questions, greetings, or casual chat; ONLY register work items for requests with 2 or more steps, explicit constraints/requirements to preserve across turns or compaction, or follow-up verification/deployment instructions. Only open, in_progress, and blocked statuses are allowed via MCP; verified_done and dropped_by_user are host/user-only. Omitting sessionId automatically uses the current bound session.",
            "annotations": upsert_annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": session_id_prop,
                    "id": { "type": "string" },
                    "originTurnSeq": { "type": "integer", "minimum": 0 },
                    "title": { "type": "string" },
                    "assignee": { "type": "string" },
                    "dependsOn": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "verbatimConstraint": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["open", "in_progress", "blocked"]
                    },
                    "expectedRevision": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Required as 0 when creating with a caller-chosen id, and as the current revision when updating an existing item. Optional (or 0) when the server assigns the id."
                    },
                    "idempotencyKey": { "type": "string" },
                    "items": {
                        "type": "array",
                        "minItems": 1,
                        "description": "Optional atomic batch of work items to create or update in one transaction.",
                        "items": item_schema
                    }
                },
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "created": { "type": ["boolean", "null"] },
                    "workItem": nullable_record_schema,
                    "createdCount": { "type": ["integer", "null"], "minimum": 0 },
                    "updatedCount": { "type": ["integer", "null"], "minimum": 0 },
                    "items": {
                        "type": ["array", "null"],
                        "items": record_schema
                    },
                    "workItems": {
                        "type": "array",
                        "items": record_schema
                    },
                    "seq": { "type": "integer", "minimum": 0 },
                    "deduplicated": { "type": "boolean" }
                },
                "required": [
                    "sessionId",
                    "created",
                    "workItem",
                    "createdCount",
                    "updatedCount",
                    "items",
                    "workItems",
                    "seq",
                    "deduplicated"
                ],
                "additionalProperties": false
            }
        }),
        json!({
            "name": MCP_TOOL_WORK_ITEMS_TRANSITION,
            "description": "Transition a session work item among open, in_progress, and blocked statuses. Optional doneEvidence (non-blank, <= 2000 chars) is accepted only when status is in_progress to record doneReport without becoming verified_done. verified_done and dropped_by_user are host/user-only and rejected on agent MCP calls. Omitting sessionId automatically uses the current bound session.",
            "annotations": transition_annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": session_id_prop,
                    "itemId": { "type": "string" },
                    "status": {
                        "type": "string",
                        "enum": ["open", "in_progress", "blocked"]
                    },
                    "doneEvidence": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 2000,
                        "description": "Optional completion report evidence accepted only when status is in_progress. Records doneReport while keeping status in_progress."
                    },
                    "title": { "type": "string" },
                    "assignee": { "type": "string" },
                    "dependsOn": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "expectedRevision": { "type": "integer", "minimum": 1 },
                    "idempotencyKey": { "type": "string" }
                },
                "required": ["itemId", "status", "expectedRevision"],
                "additionalProperties": false
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "workItem": record_schema,
                    "workItems": {
                        "type": "array",
                        "items": record_schema
                    },
                    "seq": { "type": "integer", "minimum": 0 },
                    "deduplicated": { "type": "boolean" }
                },
                "required": ["sessionId", "workItem", "workItems", "seq", "deduplicated"],
                "additionalProperties": false
            }
        }),
    ]
}

fn require_mcp_string(args: &Value, key: &str, code: &'static str) -> Result<String, DbError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .ok_or_else(|| DbError::InvalidInput {
            code,
            message: format!("{key} must be a non-empty string"),
        })
}

fn parse_optional_mcp_session_id(args: &Value) -> Result<Option<String>, DbError> {
    match args.get("sessionId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err(DbError::InvalidInput {
            code: "missing_session_id",
            message: "sessionId must be a non-empty string".to_string(),
        }),
    }
}

fn resolve_and_authorize_mcp_session_id(
    caller: &McpCaller,
    args: &Value,
) -> Result<String, DbError> {
    let requested = parse_optional_mcp_session_id(args)?;
    match caller {
        McpCaller::HostInstallToken => requested.ok_or_else(|| DbError::InvalidInput {
            code: "missing_session_id",
            message: "sessionId must be a non-empty string".to_string(),
        }),
        McpCaller::ScopedToken { role, session_id } => {
            if role.eq_ignore_ascii_case("admin") || role.eq_ignore_ascii_case("host") {
                return requested
                    .or_else(|| {
                        let bound = session_id.trim();
                        (!bound.is_empty()).then(|| bound.to_string())
                    })
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "missing_session_id",
                        message: "sessionId must be a non-empty string".to_string(),
                    });
            }
            let bound = session_id.trim();
            if bound.is_empty() {
                return Err(DbError::Forbidden {
                    code: ERR_MCP_SESSION_SCOPE_MISMATCH,
                    message: "MCP token is not authorized to access another session's work items"
                        .to_string(),
                });
            }
            if let Some(req) = requested
                && req != bound
            {
                return Err(DbError::Forbidden {
                    code: ERR_MCP_SESSION_SCOPE_MISMATCH,
                    message: "MCP token is not authorized to access another session's work items"
                        .to_string(),
                });
            }
            Ok(bound.to_string())
        }
    }
}

const MCP_LIST_ALLOWED_KEYS: [&str; 1] = ["sessionId"];
const MCP_UPSERT_ALLOWED_KEYS: [&str; 11] = [
    "sessionId",
    "id",
    "originTurnSeq",
    "title",
    "assignee",
    "dependsOn",
    "verbatimConstraint",
    "status",
    "expectedRevision",
    "idempotencyKey",
    "items",
];
const MCP_UPSERT_BATCH_ITEM_ALLOWED_KEYS: [&str; 8] = [
    "id",
    "originTurnSeq",
    "title",
    "assignee",
    "dependsOn",
    "verbatimConstraint",
    "status",
    "expectedRevision",
];
const MCP_TRANSITION_ALLOWED_KEYS: [&str; 9] = [
    "sessionId",
    "itemId",
    "status",
    "doneEvidence",
    "title",
    "assignee",
    "dependsOn",
    "expectedRevision",
    "idempotencyKey",
];

fn reject_unknown_mcp_work_item_keys(tool: &str, args: &Value) -> Result<bool, DbError> {
    let Some(obj) = args.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_json_object",
            message: "MCP tool arguments must be a JSON object".to_string(),
        });
    };
    let (allowed, allow_policy_evidence_ref): (&[&str], bool) = match tool {
        MCP_TOOL_WORK_ITEMS_LIST => (&MCP_LIST_ALLOWED_KEYS, false),
        MCP_TOOL_WORK_ITEMS_UPSERT => (&MCP_UPSERT_ALLOWED_KEYS, true),
        MCP_TOOL_WORK_ITEMS_TRANSITION => (&MCP_TRANSITION_ALLOWED_KEYS, true),
        _ => return Ok(false),
    };
    let mut has_undeclared_evidence_ref = false;
    for key in obj.keys() {
        if allowed.contains(&key.as_str()) {
            continue;
        }
        if allow_policy_evidence_ref && key == "evidenceRef" {
            has_undeclared_evidence_ref = true;
            continue;
        }
        return Err(DbError::InvalidInput {
            code: "unknown_mcp_argument",
            message: format!("Unknown argument '{key}' for tool '{tool}'"),
        });
    }
    if tool == MCP_TOOL_WORK_ITEMS_UPSERT
        && let Some(items_val) = obj.get("items")
        && let Some(items) = items_val.as_array()
    {
        for (idx, item) in items.iter().enumerate() {
            let Some(item_obj) = item.as_object() else {
                continue;
            };
            for key in item_obj.keys() {
                if MCP_UPSERT_BATCH_ITEM_ALLOWED_KEYS.contains(&key.as_str()) {
                    continue;
                }
                if key == "evidenceRef" {
                    has_undeclared_evidence_ref = true;
                    continue;
                }
                return Err(DbError::InvalidInput {
                    code: "unknown_mcp_argument",
                    message: format!("Unknown argument 'items[{idx}].{key}' for tool '{tool}'"),
                });
            }
        }
    }
    Ok(has_undeclared_evidence_ref)
}

async fn reject_undeclared_evidence_ref_preserving_policy(
    tool: &str,
    sid: &str,
    target_item_id: Option<&str>,
    args: &Value,
    db: &Arc<DeskDb>,
) -> DbError {
    let mut candidate_objects: Vec<&Value> = vec![args];
    if let Some(items) = args.get("items").and_then(Value::as_array) {
        for item in items {
            candidate_objects.push(item);
        }
    }
    let mut target_ids: Vec<String> = Vec::new();
    if let Some(item_id) = target_item_id {
        target_ids.push(item_id.to_string());
    }
    for obj in &candidate_objects {
        if let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            target_ids.push(id.to_string());
        }
    }
    if !target_ids.is_empty() {
        let sid_q = sid.to_string();
        if let Ok(items) = run_db(db, move |d| d.list_session_work_items(&sid_q)).await
            && items
                .iter()
                .any(|item| target_ids.contains(&item.id) && item.is_terminal())
        {
            return DbError::Forbidden {
                code: ERR_MCP_TERMINAL_STATUS_LOCKED,
                message: "Agent MCP calls cannot reopen or mutate a terminal work item".to_string(),
            };
        }
    }
    if candidate_objects.iter().any(|obj| {
        obj.get("evidenceRef")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|ev| ev.eq_ignore_ascii_case(WORK_ITEM_USER_CONFIRMED_EVIDENCE))
    }) {
        return DbError::Forbidden {
            code: ERR_MCP_USER_CONFIRMED_FORBIDDEN,
            message: "Agent MCP calls cannot spoof user_confirmed completion evidence".to_string(),
        };
    }
    if candidate_objects.iter().any(|obj| {
        obj.get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|st| {
                st == WORK_ITEM_STATUS_VERIFIED_DONE || st == WORK_ITEM_STATUS_DROPPED_BY_USER
            })
    }) {
        return DbError::Forbidden {
            code: ERR_MCP_USER_ONLY_STATUS,
            message: "Agent MCP calls may only set open, in_progress, or blocked status"
                .to_string(),
        };
    }
    DbError::InvalidInput {
        code: "unknown_mcp_argument",
        message: format!("Unknown argument 'evidenceRef' for tool '{tool}'"),
    }
}

/// Executes a `desk_session_work_items_*` MCP tool call with session scope and agent authority checks.
pub async fn execute_mcp_work_items_tool(
    tool: &str,
    args: &Value,
    caller: &McpCaller,
    db: &Arc<DeskDb>,
) -> Option<Result<(Value, bool), DbError>> {
    if !is_mcp_work_items_tool(tool) {
        return None;
    }
    let has_undeclared_evidence_ref = match reject_unknown_mcp_work_item_keys(tool, args) {
        Ok(flag) => flag,
        Err(err) => return Some(Err(err)),
    };
    match tool {
        MCP_TOOL_WORK_ITEMS_LIST => {
            let sid = match resolve_and_authorize_mcp_session_id(caller, args) {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let sid_q = sid.clone();
            let res = run_db(db, move |d| d.list_session_work_items(&sid_q)).await;
            Some(res.map(|items| (json!({ "sessionId": sid, "workItems": items }), false)))
        }
        MCP_TOOL_WORK_ITEMS_UPSERT => {
            let sid = match resolve_and_authorize_mcp_session_id(caller, args) {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            if has_undeclared_evidence_ref {
                let target_id = args
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                return Some(Err(reject_undeclared_evidence_ref_preserving_policy(
                    tool,
                    sid.as_str(),
                    target_id,
                    args,
                    db,
                )
                .await));
            }
            let batch_idempotency_key = match parse_batch_idempotency_key(args) {
                Ok(k) => k,
                Err(err) => return Some(Err(err)),
            };
            let payload = match parse_upsert_work_items_payload(args) {
                Ok(parsed) => parsed,
                Err(err) => return Some(Err(err)),
            };
            match payload {
                UpsertWorkItemsPayload::Single(mut input) => {
                    input.actor = WorkItemActor::AgentMcp;
                    let sid_w = sid.clone();
                    let res = run_db(db, move |d| {
                        let outcome = d.upsert_session_work_item(&sid_w, *input)?;
                        let work_items = d.list_session_work_items(&sid_w)?;
                        Ok((outcome, work_items))
                    })
                    .await;
                    Some(res.map(|(outcome, work_items)| {
                        let did_mutate = !outcome.deduplicated;
                        (
                            json!({
                                "sessionId": sid,
                                "created": outcome.created,
                                "workItem": outcome.item,
                                "createdCount": Value::Null,
                                "updatedCount": Value::Null,
                                "items": Value::Null,
                                "workItems": work_items,
                                "seq": outcome.seq,
                                "deduplicated": outcome.deduplicated,
                            }),
                            did_mutate,
                        )
                    }))
                }
                UpsertWorkItemsPayload::Batch(mut inputs) => {
                    for input in &mut inputs {
                        input.actor = WorkItemActor::AgentMcp;
                    }
                    let sid_w = sid.clone();
                    let res = run_db(db, move |d| {
                        let batch = d.upsert_session_work_items_batch_with_idempotency(
                            &sid_w,
                            inputs,
                            batch_idempotency_key.as_deref(),
                        )?;
                        let work_items = d.list_session_work_items(&sid_w)?;
                        Ok((batch, work_items))
                    })
                    .await;
                    Some(res.map(|(batch, work_items)| {
                        let did_mutate = !batch.deduplicated;
                        let outcomes = batch.outcomes;
                        let created_count = outcomes.iter().filter(|o| o.created).count();
                        let updated_count = outcomes.len().saturating_sub(created_count);
                        let last_seq = outcomes.last().map(|o| o.seq).unwrap_or(0);
                        let items: Vec<&SessionWorkItemRecord> =
                            outcomes.iter().map(|o| &o.item).collect();
                        (
                            json!({
                                "sessionId": sid,
                                "created": Value::Null,
                                "workItem": Value::Null,
                                "createdCount": created_count,
                                "updatedCount": updated_count,
                                "items": items,
                                "workItems": work_items,
                                "seq": last_seq,
                                "deduplicated": batch.deduplicated,
                            }),
                            did_mutate,
                        )
                    }))
                }
            }
        }
        MCP_TOOL_WORK_ITEMS_TRANSITION => {
            let sid = match resolve_and_authorize_mcp_session_id(caller, args) {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            let item_id = match require_mcp_string(args, "itemId", "missing_item_id") {
                Ok(s) => s,
                Err(err) => return Some(Err(err)),
            };
            if has_undeclared_evidence_ref {
                return Some(Err(reject_undeclared_evidence_ref_preserving_policy(
                    tool,
                    sid.as_str(),
                    Some(item_id.as_str()),
                    args,
                    db,
                )
                .await));
            }
            let mut input = match parse_transition_work_item_input(args) {
                Ok(inp) => inp,
                Err(err) => return Some(Err(err)),
            };
            input.done_evidence = match parse_optional_non_null_string_field(
                args,
                "doneEvidence",
                "invalid_work_item_evidence",
                "doneEvidence",
            ) {
                Ok(val) => val,
                Err(err) => return Some(Err(err)),
            };
            input.actor = WorkItemActor::AgentMcp;
            let sid_w = sid.clone();
            let res = run_db(db, move |d| {
                let outcome =
                    d.transition_session_work_item_with_outcome(&sid_w, &item_id, input)?;
                let work_items = d.list_session_work_items(&sid_w)?;
                Ok((outcome, work_items))
            })
            .await;
            Some(res.map(|(outcome, work_items)| {
                let did_mutate = !outcome.deduplicated;
                (
                    json!({
                        "sessionId": sid,
                        "workItem": outcome.item,
                        "workItems": work_items,
                        "seq": outcome.seq,
                        "deduplicated": outcome.deduplicated,
                    }),
                    did_mutate,
                )
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use af_desk_db::{DbError, DeskDb, SessionWorkItemRecord};
    use serde_json::json;

    use super::{
        OPEN_WORK_ITEMS_HEADER, OPEN_WORK_ITEMS_MAX_BYTES, WorkItemReinjectionContext,
        WorkItemsDeliveryCache, detect_context_token_drop, is_class_b_work_items_disabled_value,
        mark_session_compacted_with_flag, observe_non_success_turn_compaction_with_flag,
        observe_turn_compaction_signals_with_flag, parse_transition_work_item_input,
        parse_upsert_work_item_input, render_open_work_items_block,
        should_reinject_open_work_items_with_flag,
    };
    use crate::session_runner::CliUsageSnapshot;

    fn sample_item(
        id: &str,
        seq: i64,
        status: &str,
        title: &str,
        constraint: Option<&str>,
    ) -> SessionWorkItemRecord {
        SessionWorkItemRecord {
            id: id.to_string(),
            session_id: "sess-1".to_string(),
            project_id: None,
            origin_turn_seq: seq,
            title: title.to_string(),
            assignee: None,
            depends_on: Vec::new(),
            verbatim_constraint: constraint.map(ToString::to_string),
            status: status.to_string(),
            evidence_ref: None,
            done_report: None,
            revision: 1,
            created_at: "2026-12-04T00:00:00Z".to_string(),
            updated_at: "2026-12-04T00:00:00Z".to_string(),
        }
    }

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    #[test]
    fn class_b_disable_flag_matches_exact_one_only() {
        assert!(is_class_b_work_items_disabled_value(Some("1")));
        assert!(is_class_b_work_items_disabled_value(Some(" 1 ")));
        for other in [
            Some("true"),
            Some("yes"),
            Some("on"),
            Some("0"),
            Some(""),
            None,
        ] {
            assert!(!is_class_b_work_items_disabled_value(other));
        }
    }

    #[test]
    fn render_open_work_items_block_normalizes_newlines_and_reserves_omitted_footer() {
        let multiline = vec![sample_item(
            "wi-nl",
            1,
            "open",
            "Line 1\r\nLine 2\n\nLine 3",
            Some("Keep\n\nsingle line\r\nconstraint"),
        )];
        let rendered = render_open_work_items_block(&multiline).expect("multiline block");
        assert!(!rendered.contains("\n\n"));
        assert!(!rendered.contains('\r'));
        assert_eq!(rendered.lines().count(), 2);
        assert!(rendered.contains("Line 1 Line 2 Line 3"));
        assert!(rendered.contains("Keep single line constraint"));

        let near_cap_items = vec![
            sample_item("wi-tight-1", 1, "open", &"A".repeat(1_470), None),
            sample_item("wi-tight-2", 2, "open", "Second item omitted", None),
        ];
        let tight_block = render_open_work_items_block(&near_cap_items).expect("tight block");
        assert!(tight_block.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        assert!(
            tight_block.contains("... (+1 more open work items)"),
            "omitted footer must never be silently dropped: {tight_block}"
        );
    }

    #[test]
    fn render_open_work_items_block_excludes_done_and_enforces_1536_byte_cap() {
        let items = vec![
            sample_item(
                "wi-1",
                1,
                "open",
                "Build schema",
                Some("Keep CHECK constraint"),
            ),
            sample_item(
                "wi-2",
                2,
                "verified_done",
                "Already done",
                Some("Do not inject"),
            ),
            sample_item(
                "wi-3",
                3,
                "in_progress",
                "Wire REST API",
                Some("Return HTTP 400"),
            ),
            sample_item(
                "wi-4",
                4,
                "dropped_by_user",
                "User dropped",
                Some("Skip me"),
            ),
            sample_item("wi-5", 5, "blocked", "Verify GPUI bar", Some("0 raw hex")),
        ];
        let block = render_open_work_items_block(&items).expect("open block");
        assert!(block.starts_with(OPEN_WORK_ITEMS_HEADER));
        assert!(block.contains("wi-1"));
        assert!(block.contains("Keep CHECK constraint"));
        assert!(block.contains("wi-3"));
        assert!(block.contains("Return HTTP 400"));
        assert!(block.contains("wi-5"));
        assert!(block.contains("0 raw hex"));
        assert!(!block.contains("wi-2"));
        assert!(!block.contains("Already done"));
        assert!(!block.contains("wi-4"));
        assert!(!block.contains("User dropped"));
        assert!(block.len() <= OPEN_WORK_ITEMS_MAX_BYTES);

        let huge: Vec<SessionWorkItemRecord> = (1..=40)
            .map(|i| {
                sample_item(
                    &format!("wi-{i:02}"),
                    i,
                    "open",
                    &format!("한국어 작업 항목 번호 {i:02} 세부 구현"),
                    Some("제약 조건 원문을 그대로 유지하면서 1536 바이트 상한을 초과하지 않아야 합니다."),
                )
            })
            .collect();
        let bounded = render_open_work_items_block(&huge).expect("bounded block");
        assert!(bounded.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        assert!(bounded.contains("wi-01"));
        assert!(bounded.contains("more open work items)"));
    }

    #[test]
    fn class_b_toggle_and_digest_gate_prevent_redundant_resumed_reinjection() {
        let unchanged = WorkItemReinjectionContext::default();
        assert!(!should_reinject_open_work_items_with_flag(
            false, 5, unchanged
        ));

        let changed = WorkItemReinjectionContext {
            digest_changed_or_unseen: true,
            ..Default::default()
        };
        assert!(should_reinject_open_work_items_with_flag(false, 2, changed));
        assert!(!should_reinject_open_work_items_with_flag(true, 2, changed));
        assert!(!should_reinject_open_work_items_with_flag(
            false, 0, changed
        ));

        let mut cache = WorkItemsDeliveryCache::default();
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", None, Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", Some("   "), Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("   "), "sha-a"));
        cache.record_delivered("s1", Some("res-1"), Some("sha-a"));
        assert!(!cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-b"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-2"), "sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", None, "sha-a"));
        cache.record_delivered("s1", None, Some("sha-a"));
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
        cache.record_delivered("s1", Some("res-1"), Some("sha-a"));
        cache.invalidate("s1");
        assert!(cache.is_digest_changed_or_unseen("s1", Some("res-1"), "sha-a"));
    }

    #[test]
    fn cold_turns_without_resume_token_never_suppress_open_work_items() {
        let mut cache = WorkItemsDeliveryCache::default();
        for token in [None, Some(""), Some("   ")] {
            let turn1_unseen = cache.is_digest_changed_or_unseen("s-cold", token, "sha-same");
            assert!(turn1_unseen);
            assert!(should_reinject_open_work_items_with_flag(
                false,
                2,
                WorkItemReinjectionContext {
                    digest_changed_or_unseen: turn1_unseen,
                    ..Default::default()
                },
            ));
            cache.record_delivered("s-cold", token, Some("sha-same"));

            let turn2_unseen = cache.is_digest_changed_or_unseen("s-cold", token, "sha-same");
            assert!(turn2_unseen);
            assert!(should_reinject_open_work_items_with_flag(
                false,
                2,
                WorkItemReinjectionContext {
                    digest_changed_or_unseen: turn2_unseen,
                    ..Default::default()
                },
            ));
        }

        cache.record_delivered("s-cold", Some("res-live"), Some("sha-same"));
        assert!(!cache.is_digest_changed_or_unseen("s-cold", Some("res-live"), "sha-same"));
        cache.record_delivered("s-cold", None, Some("sha-same"));
        assert!(cache.is_digest_changed_or_unseen("s-cold", Some("res-live"), "sha-same"));
    }

    #[test]
    fn mcp_work_item_tool_descriptors_restrict_status_to_non_terminal_values() {
        let descriptors = super::mcp_work_item_tool_descriptors();
        let expected = json!(["open", "in_progress", "blocked"]);
        for name in [
            super::MCP_TOOL_WORK_ITEMS_UPSERT,
            super::MCP_TOOL_WORK_ITEMS_TRANSITION,
        ] {
            let desc = descriptors
                .iter()
                .find(|d| d["name"] == name)
                .unwrap_or_else(|| panic!("missing descriptor for {name}"));
            assert_eq!(
                desc["inputSchema"]["properties"]["status"]["enum"],
                expected
            );
        }
    }

    #[test]
    fn class_b_disabled_performs_zero_desk_flags_io() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let count_flags = || -> i64 {
            db.with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM desk_flags WHERE key LIKE 'work_items_compact_pending:%'",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("count flags")
        };

        let mut usage = CliUsageSnapshot::default();
        usage.cache_metrics_mut().compact_boundary_seen = true;
        usage.cache_metrics_mut().last_context_tokens = Some(20_000);

        mark_session_compacted_with_flag(true, &db, "sess-off", "manual_compact");
        assert_eq!(count_flags(), 0);
        assert_eq!(
            observe_turn_compaction_signals_with_flag(
                true,
                &db,
                "sess-off",
                Some(120_000),
                Some(&usage),
            ),
            None
        );
        assert_eq!(count_flags(), 0);
        assert!(!observe_non_success_turn_compaction_with_flag(
            true,
            &db,
            "sess-off",
            Some(&usage),
        ));
        assert_eq!(count_flags(), 0);

        mark_session_compacted_with_flag(false, &db, "sess-on", "manual_compact");
        assert_eq!(count_flags(), 1);
    }

    #[test]
    fn strict_json_parsing_rejects_non_string_fields_fail_fast() {
        for bad_upsert in [
            json!({ "title": true }),
            json!({ "title": "Valid", "status": 123 }),
            json!({ "title": "Valid", "id": 42 }),
            json!({ "title": "Valid", "verbatimConstraint": ["bad"] }),
            json!({ "title": "Valid", "evidenceRef": { "nested": true } }),
        ] {
            let err = parse_upsert_work_item_input(&bad_upsert)
                .expect_err("non-string field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }

        for bad_transition in [
            json!({ "status": 123 }),
            json!({ "title": false }),
            json!({ "evidenceRef": 99 }),
            json!({ "verbatimConstraint": 12 }),
        ] {
            let err = parse_transition_work_item_input(&bad_transition)
                .expect_err("non-string transition field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }
    }

    #[test]
    fn context_token_drop_detects_auto_compaction_deterministically() {
        assert!(detect_context_token_drop(120_000, 35_000));
        assert!(detect_context_token_drop(20_000, 12_000));
        assert!(!detect_context_token_drop(20_000, 18_000));
        assert!(!detect_context_token_drop(5_000, 1_000));
        assert!(!detect_context_token_drop(100_000, 0));
    }

    #[test]
    fn render_open_work_items_block_orders_in_progress_before_blocked_and_open() {
        let items = vec![
            sample_item("wi-open", 1, "open", "Pending step", None),
            sample_item("wi-blocked", 2, "blocked", "Waiting on approval", None),
            sample_item("wi-active", 5, "in_progress", "Current priority step", None),
        ];
        let rendered = render_open_work_items_block(&items).expect("rendered block");
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], OPEN_WORK_ITEMS_HEADER);
        assert!(
            lines[1].contains("wi-active"),
            "first item must be in_progress: {rendered}"
        );
        assert!(
            lines[2].contains("wi-blocked"),
            "second item must be blocked: {rendered}"
        );
        assert!(
            lines[3].contains("wi-open"),
            "third item must be open: {rendered}"
        );
    }

    #[test]
    fn mcp_work_item_tool_descriptors_state_optional_session_id_batch_and_chatter_guard() {
        let descriptors = super::mcp_work_item_tool_descriptors();
        assert_eq!(descriptors.len(), 3);
        for desc in &descriptors {
            let required = desc
                .pointer("/inputSchema/required")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            assert!(
                !required.iter().any(|v| v == "sessionId"),
                "sessionId must be optional for scoped tokens: {desc}"
            );
            let sid_desc = desc
                .pointer("/inputSchema/properties/sessionId/description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            assert!(
                sid_desc.contains("bound session"),
                "sessionId schema must document auto-binding: {desc}"
            );
        }
        let upsert = descriptors
            .iter()
            .find(|d| d["name"] == super::MCP_TOOL_WORK_ITEMS_UPSERT)
            .expect("upsert descriptor");
        let upsert_desc = upsert["description"].as_str().unwrap_or_default();
        assert!(upsert_desc.contains("Do NOT call this"));
        assert!(upsert_desc.contains("2 or more steps"));
        assert!(upsert.pointer("/inputSchema/properties/items").is_some());
        let upsert_enum = upsert
            .pointer("/inputSchema/properties/status/enum")
            .and_then(serde_json::Value::as_array)
            .expect("upsert status enum");
        assert!(!upsert_enum.iter().any(|v| v == "verified_done"));
        assert!(!upsert_enum.iter().any(|v| v == "dropped_by_user"));

        let transition = descriptors
            .iter()
            .find(|d| d["name"] == super::MCP_TOOL_WORK_ITEMS_TRANSITION)
            .expect("transition descriptor");
        let trans_enum = transition
            .pointer("/inputSchema/properties/status/enum")
            .and_then(serde_json::Value::as_array)
            .expect("transition status enum");
        assert!(!trans_enum.iter().any(|v| v == "verified_done"));
        assert!(!trans_enum.iter().any(|v| v == "dropped_by_user"));
        let trans_required = transition
            .pointer("/inputSchema/required")
            .and_then(serde_json::Value::as_array)
            .expect("transition required fields");
        assert!(trans_required.iter().any(|v| v == "expectedRevision"));

        for desc in &descriptors {
            let name = desc["name"].as_str().unwrap_or("unknown");
            crate::mcp_contract::validate_codemode_tool_descriptor(desc, name).unwrap_or_else(
                |err| panic!("work_items descriptor {name} failed contract: {err}"),
            );
        }
        let list = descriptors
            .iter()
            .find(|d| d["name"] == super::MCP_TOOL_WORK_ITEMS_LIST)
            .expect("list descriptor");
        assert_eq!(list["annotations"]["readOnlyHint"], json!(true));
        assert_eq!(list["annotations"]["destructiveHint"], json!(false));
        assert_eq!(list["annotations"]["idempotentHint"], json!(true));
        assert_eq!(list["annotations"]["openWorldHint"], json!(false));
        assert_eq!(upsert["annotations"]["readOnlyHint"], json!(false));
        assert_eq!(upsert["annotations"]["destructiveHint"], json!(false));
        assert_eq!(upsert["annotations"]["idempotentHint"], json!(false));
        assert_eq!(upsert["annotations"]["openWorldHint"], json!(false));
        assert_eq!(transition["annotations"]["readOnlyHint"], json!(false));
        assert_eq!(transition["annotations"]["destructiveHint"], json!(false));
        assert_eq!(transition["annotations"]["idempotentHint"], json!(false));
        assert_eq!(transition["annotations"]["openWorldHint"], json!(false));
    }

    #[tokio::test]
    async fn session_work_items_mcp_launch_injects_safely_across_claude_codex_and_agy() {
        use crate::providers::{
            AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider,
            TurnInstructions, TurnRequest, TurnTransport,
        };
        use crate::session_runner::{ToolProfile, TurnPermissionPolicy};

        let dir = std::env::temp_dir().join(format!("af-wi-mcp-launch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let db = std::sync::Arc::new(
            DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");

        let mut state = crate::session_state::SessionRuntimeState::new(std::sync::Arc::new(
            crate::runtime_state::BotRuntimeState::new(std::sync::Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        ));
        state.report_mcp_host = Some(std::sync::Arc::new(EphemeralTestStarter));
        let state = std::sync::Arc::new(state);
        let none_when_no_listener = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Claude,
            super::SessionMcpScope::WorkItems,
        )
        .await;
        assert!(none_when_no_listener.is_none());

        state.set_local_mcp_endpoint(Some("http://127.0.0.1:45123/mcp".to_string()));
        let instructions = TurnInstructions::empty();
        let account_env = AccountRuntimeEnv::default();
        let permission = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );

        let claude_active = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Claude,
            super::SessionMcpScope::WorkItems,
        )
        .await
        .expect("claude active mcp");
        let claude_token = claude_active.attachment.token.clone();
        let claude_cfg_path = claude_active
            .attachment
            .mcp_config_path
            .clone()
            .expect("claude config path");
        assert!(claude_cfg_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&claude_cfg_path)
                .expect("stat cfg")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(
            db.verify_mcp_token(&claude_token)
                .expect("verify")
                .is_some()
        );

        let claude_transport = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "plan multi-step work",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(claude_active.attachment.clone()),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let claude_spec = claude_transport.spawn_spec();
        assert!(claude_spec.args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(
            claude_spec
                .args
                .windows(2)
                .any(|w| w == ["--mcp-config", &claude_cfg_path.display().to_string()])
        );
        assert!(
            !claude_spec.args.iter().any(|a| a.contains(&claude_token)),
            "Claude argv must never contain bearer token"
        );
        assert!(
            !claude_spec.env.values().any(|v| v.contains(&claude_token)),
            "Claude env must never contain bearer token"
        );
        let allowed_idx = claude_spec
            .args
            .iter()
            .position(|a| a == "--allowedTools")
            .expect("claude allowedTools");
        for tool in super::SESSION_WORK_ITEMS_MCP_TOOLS {
            let expected = format!(
                "mcp__{}__{}",
                super::SESSION_WORK_ITEMS_MCP_SERVER_NAME,
                tool.replace('.', "_")
            );
            assert!(claude_spec.args[allowed_idx + 1].contains(&expected));
        }

        let claude_bot_ignores = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "bot turn",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
            isolation: IsolationScope::Bot,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(claude_active.attachment.clone()),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        assert!(
            !claude_bot_ignores
                .spawn_spec()
                .args
                .iter()
                .any(|a| a == "--mcp-config")
        );

        claude_active.close().await;
        assert!(
            !claude_cfg_path.exists(),
            "Claude temp config must delete on close"
        );
        assert!(
            db.verify_mcp_token(&claude_token)
                .expect("verify revoked")
                .is_none(),
            "Session MCP token must be revoked on close"
        );

        let claude_secret = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Claude,
            super::SessionMcpScope::SecretRequest,
        )
        .await
        .expect("claude secret mcp");
        let claude_secret_cfg: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                claude_secret
                    .attachment
                    .mcp_config_path
                    .as_ref()
                    .expect("claude secret config path"),
            )
            .expect("read claude secret config"),
        )
        .expect("parse claude secret config");
        assert_eq!(
            claude_secret_cfg["mcpServers"]["afdesk_secret"]["timeout"],
            630_000
        );
        claude_secret.close().await;
        let codex_secret = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Codex,
            super::SessionMcpScope::SecretRequest,
        )
        .await
        .expect("codex secret mcp");

        let codex_active = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Codex,
            super::SessionMcpScope::WorkItems,
        )
        .await
        .expect("codex active mcp");
        let codex_token = codex_active.attachment.token.clone();
        assert!(codex_active.attachment.mcp_config_path.is_none());
        let codex_transport = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "plan multi-step work",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(codex_active.attachment.clone()),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: Some(codex_secret.attachment.clone()),
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let codex_spec = codex_transport.spawn_spec();
        assert_eq!(
            codex_spec
                .env
                .get(super::SESSION_WORK_ITEMS_TOKEN_ENV_VAR)
                .map(String::as_str),
            Some(codex_token.as_str())
        );
        assert!(
            !codex_spec.args.iter().any(|a| a.contains(&codex_token)),
            "Codex argv must never contain bearer token"
        );
        assert!(
            codex_spec.args.iter().any(|a| {
                a == "mcp_servers.afdesk_work_items.url=\"http://127.0.0.1:45123/mcp\""
            })
        );
        assert!(codex_spec.args.iter().any(|a| {
            a == "mcp_servers.afdesk_work_items.bearer_token_env_var=\"AFDESK_WORK_ITEMS_TOKEN\""
        }));
        assert!(codex_spec.args.iter().any(|a| {
            a.starts_with("mcp_servers.afdesk_work_items.enabled_tools=[")
                && a.contains(super::MCP_TOOL_WORK_ITEMS_LIST)
                && a.contains(super::MCP_TOOL_WORK_ITEMS_UPSERT)
                && a.contains(super::MCP_TOOL_WORK_ITEMS_TRANSITION)
        }));
        let call_limits: Vec<&str> = codex_spec
            .args
            .iter()
            .filter(|a| a.contains("tool_timeout_sec"))
            .map(String::as_str)
            .collect();
        assert_eq!(
            call_limits,
            ["mcp_servers.afdesk_secret.tool_timeout_sec=630"]
        );
        codex_secret.close().await;
        codex_active.close().await;
        assert!(
            db.verify_mcp_token(&codex_token)
                .expect("verify codex revoked")
                .is_none()
        );

        let agy_active = super::maybe_prepare_session_work_items_mcp(
            &db,
            &dir,
            &state,
            &sess.id,
            None,
            SupportedProvider::Agy,
            super::SessionMcpScope::WorkItems,
        )
        .await
        .expect("agy active mcp");
        let agy_token = agy_active.attachment.token.clone();
        let agy_transport = SupportedProvider::Agy.launch(&TurnRequest {
            prompt: "plan multi-step work",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: Some(agy_active.attachment.clone()),
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        match agy_transport {
            TurnTransport::AcpSession { spawn, plan } => {
                assert!(
                    !spawn.args.iter().any(|a| a.contains(&agy_token)),
                    "AGY argv must never contain bearer token"
                );
                assert!(
                    !spawn.env.values().any(|v| v.contains(&agy_token)),
                    "AGY env must never contain bearer token"
                );
                let attached = plan
                    .session_work_items_mcp
                    .expect("AGY plan must carry session_work_items_mcp");
                assert_eq!(
                    attached.server_name,
                    super::SESSION_WORK_ITEMS_MCP_SERVER_NAME
                );
                let entry = attached.acp_server_entry();
                assert_eq!(entry["type"], "http");
                assert_eq!(entry["name"], super::SESSION_WORK_ITEMS_MCP_SERVER_NAME);
                assert_eq!(entry["url"], "http://127.0.0.1:45123/mcp");
                assert_eq!(entry["headers"][0]["value"], format!("Bearer {agy_token}"));
            }
            TurnTransport::OneShotCli { .. } => panic!("AGY must produce AcpSession"),
        }
        agy_active.close().await;
        assert!(
            db.verify_mcp_token(&agy_token)
                .expect("verify agy revoked")
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_upsert_work_items_payload_rejects_mixed_batch_and_single_item_fields() {
        let valid_with_session = json!({
            "sessionId": "sess-1",
            "items": [{ "id": "wi-1", "title": "Task 1" }]
        });
        assert!(matches!(
            super::parse_upsert_work_items_payload(&valid_with_session),
            Ok(super::UpsertWorkItemsPayload::Batch(ref items)) if items.len() == 1
        ));

        let conflicting_cases = [
            json!({ "items": [{ "title": "A" }], "title": "Top level" }),
            json!({ "items": [{ "title": "A" }], "id": "wi-top" }),
            json!({ "items": [{ "title": "A" }], "itemId": "wi-top" }),
            json!({ "items": [{ "title": "A" }], "status": "open" }),
            json!({ "items": [{ "title": "A" }], "verbatimConstraint": "Keep strict" }),
            json!({ "items": [{ "title": "A" }], "originTurnSeq": 3 }),
            json!({ "items": [{ "title": "A" }], "evidenceRef": "commit:abc" }),
            json!({ "items": [{ "title": "A" }], "evidence_ref": "commit:abc" }),
        ];
        for payload in conflicting_cases {
            let err = super::parse_upsert_work_items_payload(&payload)
                .expect_err("mixed batch + single-item payload must fail fast");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_work_items_batch",
                        ..
                    }
                ),
                "unexpected error for {payload}: {err:?}"
            );
        }
    }

    #[test]
    fn cleanup_stale_session_work_items_mcp_files_removes_only_matching_regular_files() {
        let dir =
            std::env::temp_dir().join(format!("afdesk-wi-cleanup-test-{}", uuid::Uuid::new_v4()));
        let tmp_dir = dir.join("tmp");
        std::fs::create_dir_all(&tmp_dir).expect("mkdir tmp");
        let stale_a = tmp_dir.join("afdesk-work-items-mcp-1111.json");
        let stale_b = tmp_dir.join("afdesk-work-items-mcp-2222.json");
        let unrelated_ro = tmp_dir.join("afdesk-ro-mcp-3333.json");
        let unrelated_txt = tmp_dir.join("afdesk-work-items-mcp-4444.txt");
        let matching_dir = tmp_dir.join("afdesk-work-items-mcp-dir.json");
        std::fs::write(&stale_a, "{}").expect("write stale a");
        std::fs::write(&stale_b, "{}").expect("write stale b");
        std::fs::write(&unrelated_ro, "{}").expect("write ro");
        std::fs::write(&unrelated_txt, "{}").expect("write txt");
        std::fs::create_dir_all(&matching_dir).expect("mkdir matching dir");

        let removed = super::cleanup_stale_session_work_items_mcp_files(&dir);
        assert_eq!(removed, 2);
        assert!(!stale_a.exists());
        assert!(!stale_b.exists());
        assert!(unrelated_ro.exists());
        assert!(unrelated_txt.exists());
        assert!(matching_dir.is_dir());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_open_work_items_block_preserves_assignee_and_dependencies_under_byte_cap() {
        let mut active = sample_item(
            "wi-dep",
            2,
            "in_progress",
            "Implement recovery",
            Some("No side effects on retry"),
        );
        active.assignee = Some("rust-worker".to_string());
        active.depends_on = vec!["wi-schema".to_string()];

        let mut done = sample_item("wi-schema", 1, "verified_done", "Schema done", None);
        done.assignee = Some("db-worker".to_string());
        done.evidence_ref = Some("cargo test PASS".to_string());

        let block = render_open_work_items_block(&[done, active]).expect("rendered block");
        assert!(block.len() <= OPEN_WORK_ITEMS_MAX_BYTES);
        assert!(block.contains("wi-dep"));
        assert!(block.contains("assignee=rust-worker"));
        assert!(block.contains("depends_on=wi-schema"));
        assert!(!block.contains("Schema done"));
        assert!(!block.contains("db-worker"));
    }

    #[test]
    fn strict_json_parsing_validates_c52_fields_and_batch_conflicts() {
        for bad_upsert in [
            json!({ "title": "Valid", "assignee": 42 }),
            json!({ "title": "Valid", "dependsOn": "wi-1" }),
            json!({ "title": "Valid", "dependsOn": ["wi-1", 2] }),
            json!({ "title": "Valid", "expectedRevision": "1" }),
            json!({ "title": "Valid", "idempotencyKey": true }),
        ] {
            let err = parse_upsert_work_item_input(&bad_upsert)
                .expect_err("invalid c52 upsert field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }

        for bad_transition in [
            json!({ "assignee": false }),
            json!({ "dependsOn": { "id": "wi-1" } }),
            json!({ "expectedRevision": "2" }),
            json!({ "idempotencyKey": 99 }),
            json!({ "allowReopen": "false" }),
        ] {
            let err = parse_transition_work_item_input(&bad_transition)
                .expect_err("invalid c52 transition field must fail fast");
            assert!(matches!(err, DbError::InvalidInput { .. }));
        }

        for conflict_payload in [
            json!({ "items": [{ "title": "A" }], "assignee": "alice" }),
            json!({ "items": [{ "title": "A" }], "dependsOn": ["wi-0"] }),
            json!({ "items": [{ "title": "A" }], "expectedRevision": 1 }),
            json!({ "items": [{ "title": "A", "idempotencyKey": "item-key-1" }] }),
            json!({ "items": [{ "title": "A", "idempotency_key": "item-key-2" }] }),
        ] {
            let err = super::parse_upsert_work_items_payload(&conflict_payload).expect_err(
                "mixed batch + c52 top-level or per-item idempotencyKey must fail fast",
            );
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_work_items_batch",
                    ..
                }
            ));
        }
    }

    #[tokio::test]
    async fn mcp_batch_evidence_ref_preserves_agent_policy_error_codes() {
        use std::sync::Arc;

        use af_desk_db::{UpsertSessionWorkItemInput, WORK_ITEM_STATUS_VERIFIED_DONE};

        use crate::mcp_caller::McpCaller;

        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.upsert_session_work_item(
            &sess.id,
            UpsertSessionWorkItemInput {
                id: Some("wi-closed".to_string()),
                title: "Already closed".to_string(),
                status: Some(WORK_ITEM_STATUS_VERIFIED_DONE.to_string()),
                evidence_ref: Some("cargo test PASS".to_string()),
                expected_revision: Some(0),
                ..Default::default()
            },
        )
        .expect("seed closed item");

        let caller = McpCaller::ScopedToken {
            role: super::MCP_ROLE_SESSION_WORK_ITEMS.to_string(),
            session_id: sess.id.clone(),
        };

        let spoof_batch_err = super::execute_mcp_work_items_tool(
            super::MCP_TOOL_WORK_ITEMS_UPSERT,
            &json!({
                "items": [{
                    "id": "wi-open-spoof",
                    "title": "Spoof in batch",
                    "status": "verified_done",
                    "evidenceRef": "user_confirmed"
                }]
            }),
            &caller,
            &db,
        )
        .await
        .expect("tool matched")
        .expect_err("spoof in batch must fail");
        assert!(matches!(
            spoof_batch_err,
            DbError::Forbidden { code, .. } if code == af_desk_db::ERR_MCP_USER_CONFIRMED_FORBIDDEN
        ));

        let locked_batch_err = super::execute_mcp_work_items_tool(
            super::MCP_TOOL_WORK_ITEMS_UPSERT,
            &json!({
                "items": [{
                    "id": "wi-closed",
                    "title": "Overwrite closed in batch",
                    "status": "open",
                    "evidenceRef": "tampered",
                    "expectedRevision": 1
                }]
            }),
            &caller,
            &db,
        )
        .await
        .expect("tool matched")
        .expect_err("terminal overwrite in batch must fail");
        assert!(matches!(
            locked_batch_err,
            DbError::Forbidden { code, .. } if code == af_desk_db::ERR_MCP_TERMINAL_STATUS_LOCKED
        ));
    }

    struct EphemeralTestStarter;
    impl crate::session_state::ReportServerStarter for EphemeralTestStarter {
        fn start_report_server(
            self: std::sync::Arc<Self>,
            _db: std::sync::Arc<DeskDb>,
            _token: String,
            _scope: super::SessionMcpScope,
        ) -> super::ReportServerFuture {
            Box::pin(async move {
                let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                    .await
                    .ok()?;
                let port = listener.local_addr().ok()?.port();
                let url = format!("http://127.0.0.1:{port}/mcp");
                Some((url, Box::new(listener) as super::ReportServerGuard))
            })
        }
    }

    #[tokio::test]
    async fn side_chat_deliver_mcp_injects_across_all_providers_in_readonly_mode() {
        use crate::providers::{
            AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider,
            TurnInstructions, TurnRequest, TurnTransport,
        };
        use crate::session_runner::{ToolProfile, TurnPermissionPolicy};

        let dir = std::env::temp_dir().join(format!("af-sc-mcp-launch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let db = std::sync::Arc::new(
            DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "agent", "autonomy": "read_only", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create session");
        let mut runtime_state = crate::session_state::SessionRuntimeState::new(
            std::sync::Arc::new(crate::runtime_state::BotRuntimeState::new(
                std::sync::Arc::new(crate::runtime_state::ExecEnvState::default()),
            )),
        );
        runtime_state.report_mcp_host = Some(std::sync::Arc::new(EphemeralTestStarter));
        let desk_listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock desk listener");
        let desk_port = desk_listener.local_addr().expect("desk local addr").port();
        let desk_url = format!("http://127.0.0.1:{desk_port}/mcp");
        let state = std::sync::Arc::new(runtime_state);
        state.set_local_mcp_endpoint(Some(desk_url.clone()));
        let instructions = TurnInstructions::empty();
        let account_env = AccountRuntimeEnv::default();
        let readonly_perm = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        );

        std::fs::write(
            dir.join("settings.json"),
            r#"{"providers":{"agyReadOnlySandbox":true}}"#,
        )
        .expect("write settings");
        let total_token_count = || -> i64 {
            db.with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM mcp_tokens", [], |r| r.get(0))
                    .map_err(DbError::from)
            })
            .expect("count mcp_tokens")
        };
        let mut supported_count = 0usize;
        let mut unsupported_count = 0usize;
        for provider in SupportedProvider::ALL {
            let tokens_before = total_token_count();
            let active = super::maybe_prepare_session_work_items_mcp(
                &db,
                &dir,
                &state,
                &sess.id,
                None,
                provider,
                super::SessionMcpScope::SideChatDeliver,
            )
            .await;
            let supports_scoped_mcp = super::supports_scoped_session_mcp(
                provider,
                super::SessionMcpScope::SideChatDeliver,
            );
            let attachment = if supports_scoped_mcp {
                supported_count += 1;
                let active = active.expect("side chat active mcp");
                assert_ne!(
                    active.attachment.url, desk_url,
                    "side chat MCP must use dedicated ephemeral loopback port, not main desk port"
                );
                assert_eq!(
                    active.attachment.server_name,
                    super::SIDE_CHAT_DELIVER_MCP_SERVER_NAME
                );
                assert_eq!(
                    active.attachment.token_env_var,
                    super::SIDE_CHAT_DELIVER_TOKEN_ENV_VAR
                );
                assert_eq!(
                    active.attachment.allowed_tool_names,
                    vec![super::MCP_TOOL_DELIVER_TO_PARENT.to_string()]
                );
                (active.attachment.clone(), Some(active))
            } else {
                unsupported_count += 1;
                assert!(
                    active.is_none(),
                    "provider {} without scoped MCP transport must not prepare side chat MCP",
                    provider.id()
                );
                assert_eq!(
                    total_token_count(),
                    tokens_before,
                    "provider {} without scoped MCP transport must not issue MCP token",
                    provider.id()
                );
                (
                    crate::providers::SessionWorkItemsMcpAttachment {
                        url: "http://127.0.0.1:1/mcp".to_string(),
                        token: "sentinel-side-chat-token-never-expose".to_string(),
                        server_name: super::SIDE_CHAT_DELIVER_MCP_SERVER_NAME.to_string(),
                        token_env_var: super::SIDE_CHAT_DELIVER_TOKEN_ENV_VAR.to_string(),
                        allowed_tool_names: vec![super::MCP_TOOL_DELIVER_TO_PARENT.to_string()],
                        mcp_config_path: None,
                    },
                    None,
                )
            };
            let (probe_attachment, active_guard) = attachment;
            let req = TurnRequest {
                prompt: "deliver approval",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: readonly_perm,
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: Some(probe_attachment.clone()),
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            };
            let transport = match provider.try_launch_in(Some(&dir), &req) {
                Ok(t) => t,
                Err(crate::providers::ProviderError::CapabilityUnavailable { .. }) => {
                    provider.launch(&req)
                }
                Err(err) => panic!("unexpected launch error for {}: {err:?}", provider.id()),
            };
            match transport {
                TurnTransport::OneShotCli { spawn, .. } => {
                    let debug = format!("{spawn:?}");
                    assert!(
                        !debug.contains(&probe_attachment.token),
                        "token must be redacted"
                    );
                    assert!(
                        !spawn
                            .input
                            .as_deref()
                            .unwrap_or_default()
                            .contains(&probe_attachment.token),
                        "provider {} stdin must not expose side chat MCP token",
                        provider.id()
                    );
                    let joined = spawn.args.join(" ");
                    if supports_scoped_mcp {
                        assert!(
                            joined.contains(super::SIDE_CHAT_DELIVER_MCP_SERVER_NAME),
                            "provider {} args missing side chat MCP: {joined}",
                            provider.id()
                        );
                        assert!(
                            joined.contains(super::MCP_TOOL_DELIVER_TO_PARENT),
                            "provider {} args missing deliver_to_parent: {joined}",
                            provider.id()
                        );
                    } else {
                        assert!(
                            !spawn
                                .env
                                .contains_key(super::SIDE_CHAT_DELIVER_TOKEN_ENV_VAR)
                                && !spawn
                                    .env
                                    .values()
                                    .any(|v| v.contains(&probe_attachment.token)),
                            "provider {} env must not expose side chat MCP token",
                            provider.id()
                        );
                        assert!(
                            !joined.contains(&probe_attachment.token),
                            "provider {} args must not expose side chat MCP token",
                            provider.id()
                        );
                        assert!(
                            !joined.contains(super::SIDE_CHAT_DELIVER_MCP_SERVER_NAME),
                            "provider {} without scoped MCP transport must not inject side chat MCP: {joined}",
                            provider.id()
                        );
                        assert!(
                            !joined.contains(super::MCP_TOOL_DELIVER_TO_PARENT),
                            "provider {} without scoped MCP transport must not inject deliver_to_parent: {joined}",
                            provider.id()
                        );
                    }
                }
                TurnTransport::AcpSession { spawn, plan } => {
                    if supports_scoped_mcp {
                        let attached = plan
                            .session_work_items_mcp
                            .expect("ACP plan must carry side chat MCP");
                        assert_eq!(
                            attached.server_name,
                            super::SIDE_CHAT_DELIVER_MCP_SERVER_NAME
                        );
                        assert_eq!(
                            attached.allowed_tool_names,
                            vec![super::MCP_TOOL_DELIVER_TO_PARENT.to_string()]
                        );
                    } else {
                        assert!(
                            plan.session_work_items_mcp.is_none(),
                            "provider {} without scoped MCP transport must not carry side chat MCP",
                            provider.id()
                        );
                        let debug = format!("{spawn:?}");
                        assert!(
                            !debug.contains(&probe_attachment.token),
                            "provider {} debug must not expose token",
                            provider.id()
                        );
                        assert!(
                            !spawn
                                .env
                                .contains_key(super::SIDE_CHAT_DELIVER_TOKEN_ENV_VAR)
                                && !spawn
                                    .env
                                    .values()
                                    .any(|v| v.contains(&probe_attachment.token)),
                            "provider {} env must not expose side chat MCP token",
                            provider.id()
                        );
                    }
                }
            }
            if let Some(active) = active_guard {
                active.close().await;
            }
        }
        assert!(supported_count > 0);
        assert_eq!(
            supported_count + unsupported_count,
            SupportedProvider::ALL.len()
        );

        let tmp_dir = dir.join("tmp");
        std::fs::create_dir_all(&tmp_dir).expect("mkdir tmp");
        let stale = tmp_dir.join(format!(
            "{}-stale.json",
            super::SIDE_CHAT_DELIVER_MCP_FILE_PREFIX
        ));
        std::fs::write(&stale, "{}").expect("write stale");
        assert_eq!(super::cleanup_stale_side_chat_deliver_mcp_files(&dir), 1);
        assert!(!stale.exists());
        drop(desk_listener);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn work_task_mcp_capability_is_isolated_from_other_session_scopes_across_registry() {
        use crate::providers::SupportedProvider;

        let dir = std::env::temp_dir().join(format!("af-work-task-cap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let db = std::sync::Arc::new(
            DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "role": "worker", "cwd": "/tmp" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let new_state = || {
            crate::session_state::SessionRuntimeState::new(std::sync::Arc::new(
                crate::runtime_state::BotRuntimeState::new(std::sync::Arc::new(
                    crate::runtime_state::ExecEnvState::default(),
                )),
            ))
        };
        let state = std::sync::Arc::new(new_state());
        let desk_url = "http://127.0.0.1:45123/mcp";
        state.set_local_mcp_endpoint(Some(desk_url.to_string()));
        let token_count = || -> i64 {
            db.with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM mcp_tokens", [], |r| r.get(0))
                    .map_err(DbError::from)
            })
            .expect("count mcp_tokens")
        };

        for provider in SupportedProvider::ALL {
            let other_allowed = provider.descriptor().capabilities.mcp_transport
                != super::SkillTransport::Host
                && provider.todo_tracking_capability().scoped_mcp;
            let work_task_allowed = provider.supports_session_work_tools_mcp();
            assert_eq!(
                super::supports_scoped_session_mcp(provider, super::SessionMcpScope::WorkTask),
                work_task_allowed,
                "{}",
                provider.id()
            );
            for scope in [
                super::SessionMcpScope::WorkItems,
                super::SessionMcpScope::Report,
                super::SessionMcpScope::WorkItemsAndReport,
                super::SessionMcpScope::WorkItemsAndSchedule,
                super::SessionMcpScope::Schedule,
                super::SessionMcpScope::SideChatDeliver,
                super::SessionMcpScope::SecretRequest,
            ] {
                assert_eq!(
                    super::supports_scoped_session_mcp(provider, scope),
                    other_allowed,
                    "{}",
                    provider.id()
                );
            }
            if provider == SupportedProvider::Grok {
                assert!(!work_task_allowed);
                assert!(!other_allowed);
            }
        }

        let before = token_count();
        assert!(
            super::maybe_prepare_session_work_items_mcp(
                &db,
                &dir,
                &state,
                &sess.id,
                None,
                SupportedProvider::Claude,
                super::SessionMcpScope::WorkTask,
            )
            .await
            .is_none()
        );
        assert_eq!(token_count(), before);

        let mut state = new_state();
        state.report_mcp_host = Some(std::sync::Arc::new(EphemeralTestStarter));
        let state = std::sync::Arc::new(state);
        state.set_local_mcp_endpoint(Some(desk_url.to_string()));
        for provider in SupportedProvider::ALL {
            let before_provider = token_count();
            let active = super::maybe_prepare_session_work_items_mcp(
                &db,
                &dir,
                &state,
                &sess.id,
                None,
                provider,
                super::SessionMcpScope::WorkTask,
            )
            .await;
            if provider.supports_session_work_tools_mcp() {
                let active = active.expect("supported work task mcp");
                assert_ne!(active.attachment.url, desk_url, "{}", provider.id());
                assert_eq!(
                    active.attachment.allowed_tool_names,
                    super::SessionMcpScope::WorkTask
                        .tools()
                        .iter()
                        .map(|name| (*name).to_string())
                        .collect::<Vec<_>>(),
                    "{}",
                    provider.id()
                );
                active.close().await;
            } else {
                assert!(active.is_none(), "{}", provider.id());
                assert_eq!(token_count(), before_provider, "{}", provider.id());
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
