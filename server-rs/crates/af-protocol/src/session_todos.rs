use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

pub const SESSION_TODO_CONTRACT_VERSION: u32 = 1;
pub const SESSION_TODO_FALLBACK_TOOL_NAME: &str = "afdesk_todo";
pub const SESSION_TODO_MAX_ENTRIES: usize = 256;
pub const SESSION_TODO_MAX_TEXT_CHARS: usize = 280;
pub const SESSION_TODO_MAX_ENTRY_ID_CHARS: usize = 128;
pub const SESSION_TODO_MAX_CURSOR_CHARS: usize = 128;
pub const SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES: usize = 512;
pub const SESSION_TODO_STALL_REMINDER_MAX_BYTES: usize = 256;
pub const SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN: u8 = 1;
pub const SESSION_WORK_ITEMS_MAX_ROWS: usize = 200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoNativeAvailability {
    Available,
    Unavailable,
    #[default]
    #[serde(other)]
    Unknown,
}

impl TodoNativeAvailability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoCaptureKind {
    Snapshot,
    Delta,
    #[default]
    #[serde(other)]
    None,
}

impl TodoCaptureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
            Self::Delta => "delta",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTrackingCapability {
    #[serde(default)]
    pub native_availability: TodoNativeAvailability,
    #[serde(default)]
    pub capture_kind: TodoCaptureKind,
    #[serde(default)]
    pub can_disable_native: bool,
    #[serde(default)]
    pub scoped_mcp: bool,
}

impl TodoTrackingCapability {
    pub const UNKNOWN_FAIL_CLOSED: Self = Self {
        native_availability: TodoNativeAvailability::Unknown,
        capture_kind: TodoCaptureKind::None,
        can_disable_native: false,
        scoped_mcp: false,
    };
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoTrackingMode {
    NativeStructuredPlanTool,
    FallbackMcpTodoTool,
    Disabled,
    #[default]
    #[serde(other)]
    ObserveOnly,
}

impl TodoTrackingMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeStructuredPlanTool => "native_structured_plan_tool",
            Self::FallbackMcpTodoTool => "fallback_mcp_todo_tool",
            Self::ObserveOnly => "observe_only",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoTrackingReason {
    NativeStructuredAvailable,
    FallbackMcpSelected,
    HostHarnessDisabled,
    PermissionDenied,
    UnknownCapabilityFailClosed,
    UnobservableNativeTool,
    McpUnavailable,
    WorkTaskScopeClosed,
    #[default]
    #[serde(other)]
    Unknown,
}

impl TodoTrackingReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeStructuredAvailable => "native_structured_available",
            Self::FallbackMcpSelected => "fallback_mcp_selected",
            Self::HostHarnessDisabled => "host_harness_disabled",
            Self::PermissionDenied => "permission_denied",
            Self::UnknownCapabilityFailClosed => "unknown_capability_fail_closed",
            Self::UnobservableNativeTool => "unobservable_native_tool",
            Self::McpUnavailable => "mcp_unavailable",
            Self::WorkTaskScopeClosed => "work_task_scope_closed",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoSessionScopeKind {
    Standard,
    WorkTaskClosed,
    ReadOnlyExplorer,
    NoTools,
    UnattendedReject,
    ArchivedOrDeleted,
    MobileReadonly,
    #[default]
    #[serde(other)]
    Unknown,
}

impl TodoSessionScopeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::WorkTaskClosed => "work_task_closed",
            Self::ReadOnlyExplorer => "read_only_explorer",
            Self::NoTools => "no_tools",
            Self::UnattendedReject => "unattended_reject",
            Self::ArchivedOrDeleted => "archived_or_deleted",
            Self::MobileReadonly => "mobile_readonly",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTrackingContext {
    #[serde(default)]
    pub permission_allows_mutation: bool,
    #[serde(default)]
    pub host_harness_disabled: bool,
    #[serde(default)]
    pub native_confirmed_disabled: bool,
    #[serde(default)]
    pub work_task_todo_explicitly_opened: bool,
    #[serde(default)]
    pub session_scope: TodoSessionScopeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoTrackingDecision {
    pub mode: TodoTrackingMode,
    pub reason: TodoTrackingReason,
    pub expose_fallback_mcp: bool,
    pub reject_direct_fallback_call: bool,
    pub preserves_existing_scope_tools: bool,
    pub allows_read_updates: bool,
}

impl TodoTrackingDecision {
    const fn disabled(allows_read_updates: bool) -> Self {
        Self {
            mode: TodoTrackingMode::Disabled,
            reason: TodoTrackingReason::PermissionDenied,
            expose_fallback_mcp: false,
            reject_direct_fallback_call: true,
            preserves_existing_scope_tools: false,
            allows_read_updates,
        }
    }

    const fn observe_only(reason: TodoTrackingReason) -> Self {
        Self {
            mode: TodoTrackingMode::ObserveOnly,
            reason,
            expose_fallback_mcp: false,
            reject_direct_fallback_call: true,
            preserves_existing_scope_tools: true,
            allows_read_updates: true,
        }
    }

    const fn native_structured() -> Self {
        Self {
            mode: TodoTrackingMode::NativeStructuredPlanTool,
            reason: TodoTrackingReason::NativeStructuredAvailable,
            expose_fallback_mcp: false,
            reject_direct_fallback_call: true,
            preserves_existing_scope_tools: true,
            allows_read_updates: true,
        }
    }

    const fn fallback_mcp() -> Self {
        Self {
            mode: TodoTrackingMode::FallbackMcpTodoTool,
            reason: TodoTrackingReason::FallbackMcpSelected,
            expose_fallback_mcp: true,
            reject_direct_fallback_call: false,
            preserves_existing_scope_tools: true,
            allows_read_updates: true,
        }
    }
}

const fn resolve_fallback_path(
    cap: &TodoTrackingCapability,
    ctx: &TodoTrackingContext,
) -> TodoTrackingDecision {
    if ctx.host_harness_disabled {
        TodoTrackingDecision::observe_only(TodoTrackingReason::HostHarnessDisabled)
    } else if cap.scoped_mcp {
        TodoTrackingDecision::fallback_mcp()
    } else {
        TodoTrackingDecision::observe_only(TodoTrackingReason::McpUnavailable)
    }
}

pub const fn resolve_todo_tracking_mode(
    cap: &TodoTrackingCapability,
    ctx: &TodoTrackingContext,
) -> TodoTrackingDecision {
    match ctx.session_scope {
        TodoSessionScopeKind::MobileReadonly => return TodoTrackingDecision::disabled(true),
        TodoSessionScopeKind::NoTools
        | TodoSessionScopeKind::UnattendedReject
        | TodoSessionScopeKind::ArchivedOrDeleted => return TodoTrackingDecision::disabled(false),
        TodoSessionScopeKind::WorkTaskClosed if !ctx.work_task_todo_explicitly_opened => {
            return TodoTrackingDecision::observe_only(TodoTrackingReason::WorkTaskScopeClosed);
        }
        TodoSessionScopeKind::ReadOnlyExplorer | TodoSessionScopeKind::Unknown => {
            return TodoTrackingDecision::observe_only(TodoTrackingReason::PermissionDenied);
        }
        TodoSessionScopeKind::Standard | TodoSessionScopeKind::WorkTaskClosed => {}
    }

    if !ctx.permission_allows_mutation {
        return TodoTrackingDecision::observe_only(TodoTrackingReason::PermissionDenied);
    }

    match cap.native_availability {
        TodoNativeAvailability::Available => {
            if !matches!(cap.capture_kind, TodoCaptureKind::None) {
                TodoTrackingDecision::native_structured()
            } else if cap.can_disable_native && ctx.native_confirmed_disabled {
                resolve_fallback_path(cap, ctx)
            } else {
                TodoTrackingDecision::observe_only(TodoTrackingReason::UnobservableNativeTool)
            }
        }
        TodoNativeAvailability::Unavailable => resolve_fallback_path(cap, ctx),
        TodoNativeAvailability::Unknown => {
            TodoTrackingDecision::observe_only(TodoTrackingReason::UnknownCapabilityFailClosed)
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStepStatus {
    InProgress,
    #[serde(alias = "done")]
    Completed,
    #[default]
    #[serde(other)]
    Pending,
}

impl TodoStepStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }

    pub fn parse_lossy(raw: &str) -> Self {
        match raw.trim() {
            "in_progress" => Self::InProgress,
            "completed" | "done" => Self::Completed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStepWriteStatus {
    Pending,
    InProgress,
    Completed,
}

impl TodoStepWriteStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }

    pub const fn to_step_status(self) -> TodoStepStatus {
        match self {
            Self::Pending => TodoStepStatus::Pending,
            Self::InProgress => TodoStepStatus::InProgress,
            Self::Completed => TodoStepStatus::Completed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPlanSource {
    NativeTool,
    FallbackMcp,
    ObservedProvisional,
    LegacyMigrated,
}

impl TodoPlanSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeTool => "native_tool",
            Self::FallbackMcp => "fallback_mcp",
            Self::ObservedProvisional => "observed_provisional",
            Self::LegacyMigrated => "legacy_migrated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPlanChangeSemantics {
    ReplaceComplete,
    Patch,
    Clear,
    Split,
}

impl TodoPlanChangeSemantics {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReplaceComplete => "replace_complete",
            Self::Patch => "patch",
            Self::Clear => "clear",
            Self::Split => "split",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TodoPlanEntry {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    pub position: u32,
    pub entry_revision: u64,
    pub text: String,
    pub status: TodoStepStatus,
    pub source: TodoPlanSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActiveTodoPlanSnapshot {
    pub plan_id: String,
    pub root_thread_id: String,
    pub generation: u64,
    pub plan_revision: u64,
    pub active: bool,
    pub source: TodoPlanSource,
    pub turn_id: String,
    pub last_seq: u64,
    #[serde(default)]
    pub entries: Vec<TodoPlanEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TodoPlanChangeEnvelope {
    pub session_id: String,
    pub root_thread_id: String,
    pub turn_id: String,
    pub attempt_id: String,
    pub generation: u64,
    pub plan_id: String,
    pub source: TodoPlanSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_cursor: Option<String>,
    pub operation_id: String,
    pub base_revision: u64,
    pub semantics: TodoPlanChangeSemantics,
    #[serde(default)]
    pub entries: Vec<TodoPlanEntry>,
    #[serde(default)]
    pub remove: Vec<String>,
    pub complete_input: bool,
    pub confirmed: bool,
    pub correlation_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackTodoOp {
    Read,
    Replace,
    Patch,
    Split,
    Remove,
    Clear,
}

impl FallbackTodoOp {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Replace => "replace",
            Self::Patch => "patch",
            Self::Split => "split",
            Self::Remove => "remove",
            Self::Clear => "clear",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FallbackTodoEntryInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    pub text: String,
    pub status: TodoStepWriteStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FallbackTodoToolRequest {
    pub op: FallbackTodoOp,
    pub operation_id: String,
    pub base_revision: u64,
    #[serde(default)]
    pub entries: Vec<FallbackTodoEntryInput>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default)]
    pub complete_input: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FallbackTodoToolResponse {
    pub plan_id: String,
    pub plan_revision: u64,
    #[serde(default)]
    pub assigned_ids: Vec<String>,
    pub changed: bool,
    pub active_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemActor {
    Human,
    Agent,
    System,
}

impl WorkItemActor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemConflictCode {
    WorkItemRevisionConflict,
    WorkItemHumanProtected,
    WorkItemTerminalLocked,
    WorkItemIdempotencyMismatch,
    WorkItemDependencyIncomplete,
    WorkItemLimitExceeded,
}

impl WorkItemConflictCode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::WorkItemRevisionConflict => "work_item_revision_conflict",
            Self::WorkItemHumanProtected => "work_item_human_protected",
            Self::WorkItemTerminalLocked => "work_item_terminal_locked",
            Self::WorkItemIdempotencyMismatch => "work_item_idempotency_mismatch",
            Self::WorkItemDependencyIncomplete => "work_item_dependency_incomplete",
            Self::WorkItemLimitExceeded => "work_item_limit_exceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkItemProtectionPolicy {
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub human_protected: bool,
    pub last_editor: WorkItemActor,
    pub revision: u64,
    #[serde(default)]
    pub terminal_locked: bool,
}

impl WorkItemProtectionPolicy {
    pub const fn is_protected_from_agent(&self) -> bool {
        self.pinned || self.human_protected || matches!(self.last_editor, WorkItemActor::Human)
    }

    pub fn check_mutation(
        &self,
        actor: WorkItemActor,
        expected_revision: Option<u64>,
        is_caller_chosen_create: bool,
        target_status: Option<&str>,
        forge_user_confirmed: bool,
    ) -> Result<(), WorkItemConflictCode> {
        if is_caller_chosen_create && self.revision != 0 {
            return Err(WorkItemConflictCode::WorkItemRevisionConflict);
        }
        let required_revision = if is_caller_chosen_create {
            0
        } else {
            self.revision
        };
        if expected_revision != Some(required_revision) {
            return Err(WorkItemConflictCode::WorkItemRevisionConflict);
        }
        if matches!(actor, WorkItemActor::Agent) {
            if self.terminal_locked {
                return Err(WorkItemConflictCode::WorkItemTerminalLocked);
            }
            if self.is_protected_from_agent() || forge_user_confirmed {
                return Err(WorkItemConflictCode::WorkItemHumanProtected);
            }
            if matches!(target_status, Some("verified_done" | "dropped_by_user")) {
                return Err(WorkItemConflictCode::WorkItemTerminalLocked);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoValidationError {
    InvalidIdentifier,
    InvalidCursor,
    MissingEntryId,
    InvalidEntryId,
    DuplicateEntryId,
    EmptyEntryText,
    EntryTextTooLong,
    EntryTextContainsNul,
    EntryTextContainsControlOrBidi,
    TooManyEntries,
    TooManyRemovals,
    DuplicateRemovalId,
    ConflictingEntryAndRemove,
    UnconfirmedWrite,
    IncompleteReplaceForbidden,
    EmptyPatch,
    EmptyRemove,
    EntriesNotAllowedForOp,
    ClearMustBeEmpty,
    ReadMustBeEmpty,
    SplitRequiresMultipleChildren,
    SplitMissingSupersedesId,
    SelfSupersedesForbidden,
    RemoveNotAllowedForOp,
    CompactionSummaryTooLarge,
    CompactionSummaryContainsNul,
    CompactionSummaryContainsControlOrBidi,
    StallReminderTooLarge,
    StallReminderContainsNul,
    StallReminderContainsControlOrBidi,
    StallReminderLimitExceeded,
}

impl TodoValidationError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidIdentifier => "invalid_identifier",
            Self::InvalidCursor => "invalid_cursor",
            Self::MissingEntryId => "missing_entry_id",
            Self::InvalidEntryId => "invalid_entry_id",
            Self::DuplicateEntryId => "duplicate_entry_id",
            Self::EmptyEntryText => "empty_entry_text",
            Self::EntryTextTooLong => "entry_text_too_long",
            Self::EntryTextContainsNul => "entry_text_contains_nul",
            Self::EntryTextContainsControlOrBidi => "entry_text_contains_control_or_bidi",
            Self::TooManyEntries => "too_many_entries",
            Self::TooManyRemovals => "too_many_removals",
            Self::DuplicateRemovalId => "duplicate_removal_id",
            Self::ConflictingEntryAndRemove => "conflicting_entry_and_remove",
            Self::UnconfirmedWrite => "unconfirmed_write",
            Self::IncompleteReplaceForbidden => "incomplete_replace_forbidden",
            Self::EmptyPatch => "empty_patch",
            Self::EmptyRemove => "empty_remove",
            Self::EntriesNotAllowedForOp => "entries_not_allowed_for_op",
            Self::ClearMustBeEmpty => "clear_must_be_empty",
            Self::ReadMustBeEmpty => "read_must_be_empty",
            Self::SplitRequiresMultipleChildren => "split_requires_multiple_children",
            Self::SplitMissingSupersedesId => "split_missing_supersedes_id",
            Self::SelfSupersedesForbidden => "self_supersedes_forbidden",
            Self::RemoveNotAllowedForOp => "remove_not_allowed_for_op",
            Self::CompactionSummaryTooLarge => "compaction_summary_too_large",
            Self::CompactionSummaryContainsNul => "compaction_summary_contains_nul",
            Self::CompactionSummaryContainsControlOrBidi => {
                "compaction_summary_contains_control_or_bidi"
            }
            Self::StallReminderTooLarge => "stall_reminder_too_large",
            Self::StallReminderContainsNul => "stall_reminder_contains_nul",
            Self::StallReminderContainsControlOrBidi => "stall_reminder_contains_control_or_bidi",
            Self::StallReminderLimitExceeded => "stall_reminder_limit_exceeded",
        }
    }
}

impl fmt::Display for TodoValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for TodoValidationError {}

fn is_bidi_or_format_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

fn has_any_control_or_bidi(raw: &str) -> bool {
    raw.chars()
        .any(|c| c.is_control() || is_bidi_or_format_control(c))
}

fn has_unsafe_control_or_bidi(text: &str) -> bool {
    text.chars()
        .any(|c| (c.is_control() && !matches!(c, '\n' | '\t')) || is_bidi_or_format_control(c))
}

pub fn is_valid_id(raw: &str, max_chars: usize) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed == raw
        && !has_any_control_or_bidi(raw)
        && raw.chars().count() <= max_chars
}

fn validate_entry_text(raw: &str) -> Result<(), TodoValidationError> {
    if raw.trim().is_empty() {
        return Err(TodoValidationError::EmptyEntryText);
    }
    if raw.contains('\0') {
        return Err(TodoValidationError::EntryTextContainsNul);
    }
    if has_unsafe_control_or_bidi(raw) {
        return Err(TodoValidationError::EntryTextContainsControlOrBidi);
    }
    if raw.chars().count() > SESSION_TODO_MAX_TEXT_CHARS {
        return Err(TodoValidationError::EntryTextTooLong);
    }
    Ok(())
}

impl ActiveTodoPlanSnapshot {
    pub fn validate(&self) -> Result<(), TodoValidationError> {
        if !is_valid_id(&self.plan_id, SESSION_TODO_MAX_ENTRY_ID_CHARS)
            || !is_valid_id(&self.root_thread_id, SESSION_TODO_MAX_ENTRY_ID_CHARS)
            || !is_valid_id(&self.turn_id, SESSION_TODO_MAX_ENTRY_ID_CHARS)
        {
            return Err(TodoValidationError::InvalidIdentifier);
        }
        if self.entries.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyEntries);
        }
        let mut seen_ids = BTreeSet::new();
        for entry in &self.entries {
            if entry.entry_id.trim().is_empty() {
                return Err(TodoValidationError::MissingEntryId);
            }
            if !is_valid_id(&entry.entry_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidEntryId);
            }
            if !seen_ids.insert(entry.entry_id.as_str()) {
                return Err(TodoValidationError::DuplicateEntryId);
            }
            if let Some(native_id) = entry.native_id.as_deref()
                && !is_valid_id(native_id, SESSION_TODO_MAX_ENTRY_ID_CHARS)
            {
                return Err(TodoValidationError::InvalidIdentifier);
            }
            if let Some(supersedes_id) = entry.supersedes_id.as_deref() {
                if !is_valid_id(supersedes_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                    return Err(TodoValidationError::InvalidEntryId);
                }
                if supersedes_id == entry.entry_id {
                    return Err(TodoValidationError::SelfSupersedesForbidden);
                }
            }
            validate_entry_text(&entry.text)?;
        }
        Ok(())
    }
}

impl TodoPlanChangeEnvelope {
    pub fn validate(&self) -> Result<(), TodoValidationError> {
        for required in [
            self.session_id.as_str(),
            self.root_thread_id.as_str(),
            self.turn_id.as_str(),
            self.attempt_id.as_str(),
            self.plan_id.as_str(),
            self.operation_id.as_str(),
            self.correlation_id.as_str(),
        ] {
            if !is_valid_id(required, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidIdentifier);
            }
        }
        if let Some(source_cursor) = self.source_cursor.as_deref()
            && !is_valid_id(source_cursor, SESSION_TODO_MAX_CURSOR_CHARS)
        {
            return Err(TodoValidationError::InvalidCursor);
        }
        if !self.confirmed {
            return Err(TodoValidationError::UnconfirmedWrite);
        }
        if self.entries.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyEntries);
        }
        if self.remove.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyRemovals);
        }

        let mut seen_removals = BTreeSet::new();
        for id in &self.remove {
            if !is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidEntryId);
            }
            if !seen_removals.insert(id.as_str()) {
                return Err(TodoValidationError::DuplicateRemovalId);
            }
        }

        match self.semantics {
            TodoPlanChangeSemantics::ReplaceComplete => {
                if !self.complete_input {
                    return Err(TodoValidationError::IncompleteReplaceForbidden);
                }
                if !self.remove.is_empty() {
                    return Err(TodoValidationError::RemoveNotAllowedForOp);
                }
            }
            TodoPlanChangeSemantics::Clear => {
                if !self.entries.is_empty() || !self.remove.is_empty() {
                    return Err(TodoValidationError::ClearMustBeEmpty);
                }
            }
            TodoPlanChangeSemantics::Patch => {
                if self.entries.is_empty() && self.remove.is_empty() {
                    return Err(TodoValidationError::EmptyPatch);
                }
            }
            TodoPlanChangeSemantics::Split => {
                if self.entries.len() < 2 {
                    return Err(TodoValidationError::SplitRequiresMultipleChildren);
                }
                if !self.remove.is_empty() {
                    return Err(TodoValidationError::RemoveNotAllowedForOp);
                }
            }
        }

        let mut seen_entries = BTreeSet::new();
        let mut split_children_by_parent: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &self.entries {
            if entry.entry_id.trim().is_empty() {
                return Err(TodoValidationError::MissingEntryId);
            }
            if !is_valid_id(&entry.entry_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidEntryId);
            }
            if !seen_entries.insert(entry.entry_id.as_str()) {
                return Err(TodoValidationError::DuplicateEntryId);
            }
            if seen_removals.contains(entry.entry_id.as_str()) {
                return Err(TodoValidationError::ConflictingEntryAndRemove);
            }
            if let Some(native_id) = entry.native_id.as_deref()
                && !is_valid_id(native_id, SESSION_TODO_MAX_ENTRY_ID_CHARS)
            {
                return Err(TodoValidationError::InvalidIdentifier);
            }
            match self.semantics {
                TodoPlanChangeSemantics::Split => match entry.supersedes_id.as_deref() {
                    Some(supersedes_id)
                        if is_valid_id(supersedes_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) =>
                    {
                        if supersedes_id == entry.entry_id {
                            return Err(TodoValidationError::SelfSupersedesForbidden);
                        }
                        *split_children_by_parent.entry(supersedes_id).or_insert(0) += 1;
                    }
                    Some(_) => return Err(TodoValidationError::InvalidEntryId),
                    None => return Err(TodoValidationError::SplitMissingSupersedesId),
                },
                _ => {
                    if let Some(supersedes_id) = entry.supersedes_id.as_deref() {
                        if !is_valid_id(supersedes_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                            return Err(TodoValidationError::InvalidEntryId);
                        }
                        if supersedes_id == entry.entry_id {
                            return Err(TodoValidationError::SelfSupersedesForbidden);
                        }
                    }
                }
            }
            validate_entry_text(&entry.text)?;
        }
        if matches!(self.semantics, TodoPlanChangeSemantics::Split)
            && split_children_by_parent.values().any(|&count| count < 2)
        {
            return Err(TodoValidationError::SplitRequiresMultipleChildren);
        }
        Ok(())
    }
}

impl FallbackTodoToolRequest {
    pub fn validate(&self) -> Result<(), TodoValidationError> {
        if !is_valid_id(&self.operation_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
            return Err(TodoValidationError::InvalidIdentifier);
        }
        if self.entries.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyEntries);
        }
        if self.remove.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyRemovals);
        }

        match self.op {
            FallbackTodoOp::Read => {
                if !self.entries.is_empty() || !self.remove.is_empty() {
                    return Err(TodoValidationError::ReadMustBeEmpty);
                }
            }
            FallbackTodoOp::Replace => {
                if !self.complete_input {
                    return Err(TodoValidationError::IncompleteReplaceForbidden);
                }
                if !self.remove.is_empty() {
                    return Err(TodoValidationError::RemoveNotAllowedForOp);
                }
            }
            FallbackTodoOp::Patch => {
                if self.entries.is_empty() {
                    return Err(TodoValidationError::EmptyPatch);
                }
                if !self.remove.is_empty() {
                    return Err(TodoValidationError::RemoveNotAllowedForOp);
                }
            }
            FallbackTodoOp::Split => {
                if self.entries.len() < 2 {
                    return Err(TodoValidationError::SplitRequiresMultipleChildren);
                }
                if !self.remove.is_empty() {
                    return Err(TodoValidationError::RemoveNotAllowedForOp);
                }
            }
            FallbackTodoOp::Remove => {
                if self.remove.is_empty() {
                    return Err(TodoValidationError::EmptyRemove);
                }
                if !self.entries.is_empty() {
                    return Err(TodoValidationError::EntriesNotAllowedForOp);
                }
            }
            FallbackTodoOp::Clear => {
                if !self.entries.is_empty() || !self.remove.is_empty() {
                    return Err(TodoValidationError::ClearMustBeEmpty);
                }
            }
        }

        let mut seen_removals = BTreeSet::new();
        for id in &self.remove {
            if !is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidEntryId);
            }
            if !seen_removals.insert(id.as_str()) {
                return Err(TodoValidationError::DuplicateRemovalId);
            }
        }

        let mut seen_entries = BTreeSet::new();
        let mut split_children_by_parent: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &self.entries {
            match self.op {
                FallbackTodoOp::Patch | FallbackTodoOp::Split => match entry.entry_id.as_deref() {
                    Some(id) if is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) => {
                        if !seen_entries.insert(id) {
                            return Err(TodoValidationError::DuplicateEntryId);
                        }
                    }
                    Some(id) if id.trim().is_empty() => {
                        return Err(TodoValidationError::MissingEntryId);
                    }
                    Some(_) => return Err(TodoValidationError::InvalidEntryId),
                    None => return Err(TodoValidationError::MissingEntryId),
                },
                _ => {
                    if let Some(id) = entry.entry_id.as_deref() {
                        if !is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                            return Err(TodoValidationError::InvalidEntryId);
                        }
                        if !seen_entries.insert(id) {
                            return Err(TodoValidationError::DuplicateEntryId);
                        }
                    }
                }
            }
            if matches!(self.op, FallbackTodoOp::Split) {
                match entry.supersedes_id.as_deref() {
                    Some(id) if is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) => {
                        if entry.entry_id.as_deref() == Some(id) {
                            return Err(TodoValidationError::SelfSupersedesForbidden);
                        }
                        *split_children_by_parent.entry(id).or_insert(0) += 1;
                    }
                    Some(_) => return Err(TodoValidationError::InvalidEntryId),
                    None => return Err(TodoValidationError::SplitMissingSupersedesId),
                }
            } else if let Some(id) = entry.supersedes_id.as_deref() {
                if !is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                    return Err(TodoValidationError::InvalidEntryId);
                }
                if entry.entry_id.as_deref() == Some(id) {
                    return Err(TodoValidationError::SelfSupersedesForbidden);
                }
            }
            validate_entry_text(&entry.text)?;
        }
        if matches!(self.op, FallbackTodoOp::Split)
            && split_children_by_parent.values().any(|&count| count < 2)
        {
            return Err(TodoValidationError::SplitRequiresMultipleChildren);
        }
        Ok(())
    }
}

impl FallbackTodoToolResponse {
    pub fn validate(&self) -> Result<(), TodoValidationError> {
        if !is_valid_id(&self.plan_id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
            return Err(TodoValidationError::InvalidIdentifier);
        }
        if self.active_count as usize > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyEntries);
        }
        if self.assigned_ids.len() > SESSION_TODO_MAX_ENTRIES {
            return Err(TodoValidationError::TooManyEntries);
        }
        let mut seen = BTreeSet::new();
        for id in &self.assigned_ids {
            if !is_valid_id(id, SESSION_TODO_MAX_ENTRY_ID_CHARS) {
                return Err(TodoValidationError::InvalidEntryId);
            }
            if !seen.insert(id.as_str()) {
                return Err(TodoValidationError::DuplicateEntryId);
            }
        }
        Ok(())
    }
}

pub fn validate_compaction_summary(summary: &str) -> Result<(), TodoValidationError> {
    if summary.contains('\0') {
        return Err(TodoValidationError::CompactionSummaryContainsNul);
    }
    if has_unsafe_control_or_bidi(summary) {
        return Err(TodoValidationError::CompactionSummaryContainsControlOrBidi);
    }
    if summary.len() > SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES {
        return Err(TodoValidationError::CompactionSummaryTooLarge);
    }
    Ok(())
}

pub fn validate_stall_reminder(
    reminder: &str,
    sent_this_turn: u8,
) -> Result<(), TodoValidationError> {
    if sent_this_turn >= SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN {
        return Err(TodoValidationError::StallReminderLimitExceeded);
    }
    if reminder.contains('\0') {
        return Err(TodoValidationError::StallReminderContainsNul);
    }
    if has_unsafe_control_or_bidi(reminder) {
        return Err(TodoValidationError::StallReminderContainsControlOrBidi);
    }
    if reminder.len() > SESSION_TODO_STALL_REMINDER_MAX_BYTES {
        return Err(TodoValidationError::StallReminderTooLarge);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const MODES_FIXTURE: &str =
        include_str!("../../../../design/fixtures/session-todos/v1/01-todo-tracking-modes.json");
    const LIFECYCLE_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/session-todos/v1/02-plan-change-and-lifecycle.json"
    );
    const PROTECTION_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/session-todos/v1/03-work-item-protection-conflicts.json"
    );
    const FALLBACK_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/session-todos/v1/04-fallback-mcp-and-compaction-budget.json"
    );
    const ACCESS_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/session-todos/v1/05-access-control-and-completion-boundary.json"
    );

    #[test]
    fn all_fixtures_share_schema_version_and_no_forbidden_tokens() {
        for (name, raw) in [
            ("01-todo-tracking-modes.json", MODES_FIXTURE),
            ("02-plan-change-and-lifecycle.json", LIFECYCLE_FIXTURE),
            ("03-work-item-protection-conflicts.json", PROTECTION_FIXTURE),
            (
                "04-fallback-mcp-and-compaction-budget.json",
                FALLBACK_FIXTURE,
            ),
            (
                "05-access-control-and-completion-boundary.json",
                ACCESS_FIXTURE,
            ),
        ] {
            let doc: Value = serde_json::from_str(raw).expect("valid fixture json");
            assert_eq!(
                doc["schema"].as_u64(),
                Some(u64::from(SESSION_TODO_CONTRACT_VERSION)),
                "schema mismatch in {name}"
            );
            let forbidden_snake = format!("{}_{}", "class", "b");
            let forbidden_pascal = format!("{}{}", "class", "b");
            let lower = raw.to_ascii_lowercase();
            assert!(
                !lower.contains(&forbidden_snake),
                "forbidden wire token in {name}"
            );
            assert!(
                !lower.contains(&forbidden_pascal),
                "forbidden wire token in {name}"
            );
        }
    }

    #[test]
    fn todo_tracking_modes_fixture_resolves_deterministically() {
        let doc: Value = serde_json::from_str(MODES_FIXTURE).expect("modes fixture");
        let cases = doc["cases"].as_array().expect("cases");
        assert!(cases.len() >= 14);
        for case in cases {
            let name = case["name"].as_str().expect("case name");
            let cap: TodoTrackingCapability =
                serde_json::from_value(case["capability"].clone()).expect("capability parse");
            let ctx: TodoTrackingContext =
                serde_json::from_value(case["context"].clone()).expect("context parse");
            let expected: TodoTrackingDecision =
                serde_json::from_value(case["expected"].clone()).expect("expected parse");
            let actual = resolve_todo_tracking_mode(&cap, &ctx);
            assert_eq!(actual, expected, "decision mismatch for {name}");
            assert_eq!(
                actual.expose_fallback_mcp,
                actual.mode == TodoTrackingMode::FallbackMcpTodoTool,
                "single-writer expose invariant for {name}"
            );
            assert_eq!(
                actual.reject_direct_fallback_call, !actual.expose_fallback_mcp,
                "single-writer reject invariant for {name}"
            );
        }

        let empty_cap: TodoTrackingCapability =
            serde_json::from_value(doc["missingAndFutureFallback"]["emptyObject"].clone())
                .expect("empty cap");
        assert_eq!(empty_cap, TodoTrackingCapability::UNKNOWN_FAIL_CLOSED);
        let std_ctx = TodoTrackingContext {
            permission_allows_mutation: true,
            host_harness_disabled: false,
            native_confirmed_disabled: false,
            work_task_todo_explicitly_opened: false,
            session_scope: TodoSessionScopeKind::Standard,
        };
        assert_eq!(
            resolve_todo_tracking_mode(&empty_cap, &std_ctx).mode,
            TodoTrackingMode::ObserveOnly
        );

        let future_cap: TodoTrackingCapability =
            serde_json::from_value(doc["missingAndFutureFallback"]["futureUnknown"].clone())
                .expect("future cap");
        assert_eq!(
            future_cap.native_availability,
            TodoNativeAvailability::Unknown
        );
        assert_eq!(future_cap.capture_kind, TodoCaptureKind::None);
        let future_decision = resolve_todo_tracking_mode(&future_cap, &std_ctx);
        assert_eq!(future_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(
            future_decision.reason,
            TodoTrackingReason::UnknownCapabilityFailClosed
        );
    }

    #[test]
    fn plan_change_and_lifecycle_fixture_validates_snapshots_and_envelopes() {
        let doc: Value = serde_json::from_str(LIFECYCLE_FIXTURE).expect("lifecycle fixture");

        assert!(doc["snapshots"]["neverEmitted"].is_null());
        let cleared: ActiveTodoPlanSnapshot =
            serde_json::from_value(doc["snapshots"]["explicitClear"].clone())
                .expect("explicit clear snapshot");
        assert!(cleared.validate().is_ok());
        assert!(cleared.entries.is_empty());

        let active: ActiveTodoPlanSnapshot =
            serde_json::from_value(doc["snapshots"]["activePlan"].clone()).expect("active plan");
        assert!(active.validate().is_ok());
        assert_eq!(
            serde_json::to_value(&active).expect("serialize active"),
            doc["snapshots"]["activePlan"]
        );

        let status_done: TodoStepStatus =
            serde_json::from_value(json!("done")).expect("legacy done alias");
        assert_eq!(status_done, TodoStepStatus::Completed);
        assert_eq!(
            serde_json::to_value(status_done).expect("canonical completed"),
            json!("completed")
        );
        assert_eq!(
            TodoStepStatus::parse_lossy("done"),
            TodoStepStatus::Completed
        );
        assert_eq!(
            TodoStepStatus::parse_lossy("future_status"),
            TodoStepStatus::Pending
        );
        let unknown_status: TodoStepStatus =
            serde_json::from_value(json!("future_status")).expect("unknown status");
        assert_eq!(unknown_status, TodoStepStatus::Pending);

        for case in doc["validEnvelopes"].as_array().expect("valid envelopes") {
            let name = case["name"].as_str().expect("case name");
            let env: TodoPlanChangeEnvelope =
                serde_json::from_value(case["envelope"].clone()).expect("valid envelope parse");
            assert!(env.validate().is_ok(), "valid envelope {name}");
            assert_eq!(
                serde_json::to_value(&env).expect("roundtrip"),
                case["envelope"],
                "roundtrip {name}"
            );
        }

        for case in doc["rejectedEnvelopes"]
            .as_array()
            .expect("rejected envelopes")
        {
            let name = case["name"].as_str().expect("case name");
            let expected = case["expectedError"].as_str().expect("expectedError");
            if expected == "unknown_field" {
                assert!(
                    serde_json::from_value::<TodoPlanChangeEnvelope>(case["envelope"].clone())
                        .is_err(),
                    "expected unknown_field for {name}"
                );
            } else {
                let env: TodoPlanChangeEnvelope =
                    serde_json::from_value(case["envelope"].clone()).expect("parseable envelope");
                let err = env.validate().unwrap_err();
                assert_eq!(err.code(), expected, "error code mismatch for {name}");
            }
        }

        let turn_close = &doc["turnCloseSemantics"];
        assert_eq!(
            turn_close["outerCardClosesWithoutCompletingInnerSteps"].as_bool(),
            Some(true)
        );
        assert_eq!(turn_close["synthesizesRunDone"].as_bool(), Some(false));
    }

    #[test]
    fn work_item_protection_conflicts_fixture_enforces_revision_and_actor_rules() {
        let doc: Value = serde_json::from_str(PROTECTION_FIXTURE).expect("protection fixture");
        assert_eq!(
            doc["maxRows"].as_u64(),
            Some(SESSION_WORK_ITEMS_MAX_ROWS as u64)
        );
        assert_eq!(doc["autoCopyAiPlanToWorkItems"].as_bool(), Some(false));

        let codes = doc["conflictCodes"].as_array().expect("conflict codes");
        let parsed_codes: Vec<WorkItemConflictCode> = codes
            .iter()
            .map(|v| serde_json::from_value(v.clone()).expect("conflict code"))
            .collect();
        assert_eq!(parsed_codes.len(), 6);
        assert_eq!(parsed_codes[0].code(), "work_item_revision_conflict");
        assert_eq!(parsed_codes[5].code(), "work_item_limit_exceeded");

        for case in doc["mutationCases"].as_array().expect("mutationCases") {
            let name = case["name"].as_str().expect("case name");
            let policy: WorkItemProtectionPolicy =
                serde_json::from_value(case["policy"].clone()).expect("policy parse");
            let actor: WorkItemActor =
                serde_json::from_value(case["actor"].clone()).expect("actor parse");
            let expected_revision = case["expectedRevision"].as_u64();
            let is_caller_chosen_create =
                case["isCallerChosenCreate"].as_bool().expect("create flag");
            let target_status = case["targetStatus"].as_str();
            let forge_user_confirmed = case["forgeUserConfirmed"].as_bool().expect("forge flag");

            let result = policy.check_mutation(
                actor,
                expected_revision,
                is_caller_chosen_create,
                target_status,
                forge_user_confirmed,
            );
            if let Some(err_code) = case["expectedError"].as_str() {
                assert_eq!(result.unwrap_err().code(), err_code, "case {name}");
            } else {
                assert!(result.is_ok(), "expected ok for {name}");
            }
        }
    }

    #[test]
    fn fallback_mcp_and_budgets_fixture_enforces_strict_schema_and_utf8_limits() {
        let doc: Value = serde_json::from_str(FALLBACK_FIXTURE).expect("fallback fixture");
        assert_eq!(
            doc["toolName"].as_str(),
            Some(SESSION_TODO_FALLBACK_TOOL_NAME)
        );
        assert_eq!(
            doc["budgets"]["maxEntries"].as_u64(),
            Some(SESSION_TODO_MAX_ENTRIES as u64)
        );
        assert_eq!(
            doc["budgets"]["maxTextChars"].as_u64(),
            Some(SESSION_TODO_MAX_TEXT_CHARS as u64)
        );
        assert_eq!(
            doc["budgets"]["maxEntryIdChars"].as_u64(),
            Some(SESSION_TODO_MAX_ENTRY_ID_CHARS as u64)
        );
        assert_eq!(
            doc["budgets"]["compactionSummaryMaxBytes"].as_u64(),
            Some(SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES as u64)
        );
        assert_eq!(
            doc["budgets"]["stallReminderMaxBytes"].as_u64(),
            Some(SESSION_TODO_STALL_REMINDER_MAX_BYTES as u64)
        );
        assert_eq!(
            doc["budgets"]["maxStallRemindersPerTurn"].as_u64(),
            Some(u64::from(SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN))
        );

        let forbidden_args = doc["forbiddenArguments"]
            .as_array()
            .expect("forbiddenArguments");
        assert_eq!(forbidden_args.len(), 7);
        for key in forbidden_args {
            let key_name = key.as_str().expect("forbidden arg name");
            let mut req_obj = json!({
                "op": "read",
                "operationId": "op-forbidden",
                "baseRevision": 0,
                "entries": [],
                "remove": [],
                "completeInput": false
            });
            req_obj
                .as_object_mut()
                .expect("object")
                .insert(key_name.to_owned(), json!(true));
            assert!(
                serde_json::from_value::<FallbackTodoToolRequest>(req_obj).is_err(),
                "expected forbidden arg {key_name} to be rejected"
            );
        }

        for invalid_status in ["verified_done", "complete", "done", "future_status"] {
            let bad = json!({
                "op": "replace",
                "operationId": "op-bad-status",
                "baseRevision": 0,
                "entries": [
                    {
                        "text": "Step with invalid status",
                        "status": invalid_status
                    }
                ],
                "remove": [],
                "completeInput": true
            });
            assert!(
                serde_json::from_value::<FallbackTodoToolRequest>(bad).is_err(),
                "expected invalid write status {invalid_status} to be rejected"
            );
        }
        assert_eq!(
            TodoStepWriteStatus::Completed.to_step_status(),
            TodoStepStatus::Completed
        );
        assert_eq!(TodoStepWriteStatus::InProgress.as_str(), "in_progress");

        for case in doc["validRequests"].as_array().expect("validRequests") {
            let name = case["name"].as_str().expect("case name");
            let req: FallbackTodoToolRequest =
                serde_json::from_value(case["request"].clone()).expect("valid fallback request");
            assert!(req.validate().is_ok(), "valid fallback request {name}");
            let resp: FallbackTodoToolResponse =
                serde_json::from_value(case["response"].clone()).expect("valid fallback response");
            assert!(resp.validate().is_ok(), "valid fallback response {name}");
        }

        for case in doc["rejectedRequests"]
            .as_array()
            .expect("rejectedRequests")
        {
            let name = case["name"].as_str().expect("case name");
            let expected = case["expectedError"].as_str().expect("expectedError");
            if expected == "unknown_field" {
                assert!(
                    serde_json::from_value::<FallbackTodoToolRequest>(case["request"].clone())
                        .is_err(),
                    "expected unknown_field for {name}"
                );
            } else {
                let req: FallbackTodoToolRequest =
                    serde_json::from_value(case["request"].clone()).expect("parseable request");
                let err = req.validate().unwrap_err();
                assert_eq!(err.code(), expected, "error code mismatch for {name}");
            }
        }

        let valid_summary = "가".repeat(170);
        assert_eq!(valid_summary.len(), 510);
        assert!(validate_compaction_summary(&valid_summary).is_ok());
        assert!(validate_compaction_summary("line 1\nline 2\tindented").is_ok());

        let too_large_summary = "가".repeat(171);
        assert_eq!(too_large_summary.len(), 513);
        assert_eq!(
            validate_compaction_summary(&too_large_summary),
            Err(TodoValidationError::CompactionSummaryTooLarge)
        );
        assert_eq!(
            validate_compaction_summary("bad\0summary"),
            Err(TodoValidationError::CompactionSummaryContainsNul)
        );
        for bad_summary in [
            "bad\rsummary",
            "bad\x1b[31msummary",
            "bad\u{202E}summary",
            "bad\u{2066}summary",
            "bad\u{200B}summary",
            "bad\u{061C}summary",
            "bad\u{FEFF}summary",
            "bad\u{E0001}summary",
        ] {
            assert_eq!(
                validate_compaction_summary(bad_summary),
                Err(TodoValidationError::CompactionSummaryContainsControlOrBidi),
                "summary should reject control/bidi: {bad_summary:?}"
            );
        }

        let valid_reminder = "가".repeat(85);
        assert_eq!(valid_reminder.len(), 255);
        assert!(validate_stall_reminder(&valid_reminder, 0).is_ok());
        assert!(validate_stall_reminder("keep going\nstep 2", 0).is_ok());
        assert_eq!(
            validate_stall_reminder(&valid_reminder, 1),
            Err(TodoValidationError::StallReminderLimitExceeded)
        );
        let too_large_reminder = "가".repeat(86);
        assert_eq!(too_large_reminder.len(), 258);
        assert_eq!(
            validate_stall_reminder(&too_large_reminder, 0),
            Err(TodoValidationError::StallReminderTooLarge)
        );
        assert_eq!(
            validate_stall_reminder("bad\0reminder", 0),
            Err(TodoValidationError::StallReminderContainsNul)
        );
        for bad_reminder in ["bad\rreminder", "bad\x1breminder", "bad\u{2069}reminder"] {
            assert_eq!(
                validate_stall_reminder(bad_reminder, 0),
                Err(TodoValidationError::StallReminderContainsControlOrBidi),
                "reminder should reject control/bidi: {bad_reminder:?}"
            );
        }

        let max_chars_text = "가".repeat(SESSION_TODO_MAX_TEXT_CHARS);
        assert!(validate_entry_text(&max_chars_text).is_ok());
        let over_chars_text = "가".repeat(SESSION_TODO_MAX_TEXT_CHARS + 1);
        assert_eq!(
            validate_entry_text(&over_chars_text),
            Err(TodoValidationError::EntryTextTooLong)
        );
    }

    #[test]
    fn access_control_and_completion_boundary_fixture_invariants() {
        let doc: Value = serde_json::from_str(ACCESS_FIXTURE).expect("access fixture");
        assert_eq!(
            doc["completionBoundary"]["aiPlanCompletedSynthesizesRunDone"].as_bool(),
            Some(false)
        );
        assert_eq!(
            doc["completionBoundary"]["turnEndAutoCompletesSteps"].as_bool(),
            Some(false)
        );
        assert_eq!(
            doc["completionBoundary"]["autoCopyToWorkItems"].as_bool(),
            Some(false)
        );
        assert_eq!(
            doc["completionBoundary"]["liveTodoStreamWhenOnlyFallbackMcpAvailable"].as_bool(),
            Some(false)
        );
        assert_eq!(
            doc["completionBoundary"]["capabilityIdRegisteredInS0"].as_bool(),
            Some(false)
        );
        assert_eq!(
            doc["hostHarnessIsolation"]["wireReasonWhenDisabled"].as_str(),
            Some("host_harness_disabled")
        );

        let native_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Available,
            capture_kind: TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let fallback_cap = TodoTrackingCapability {
            native_availability: TodoNativeAvailability::Unavailable,
            capture_kind: TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: true,
        };
        let harness_off_decision = resolve_todo_tracking_mode(
            &fallback_cap,
            &TodoTrackingContext {
                permission_allows_mutation: true,
                host_harness_disabled: true,
                native_confirmed_disabled: false,
                work_task_todo_explicitly_opened: false,
                session_scope: TodoSessionScopeKind::Standard,
            },
        );
        assert_eq!(harness_off_decision.mode, TodoTrackingMode::ObserveOnly);
        assert_eq!(
            Some(harness_off_decision.reason.as_str()),
            doc["hostHarnessIsolation"]["wireReasonWhenDisabled"].as_str()
        );
        assert_eq!(
            Some(harness_off_decision.expose_fallback_mcp),
            doc["hostHarnessIsolation"]["fallbackToolExposed"].as_bool()
        );
        let native_harness_off = resolve_todo_tracking_mode(
            &native_cap,
            &TodoTrackingContext {
                permission_allows_mutation: true,
                host_harness_disabled: true,
                native_confirmed_disabled: false,
                work_task_todo_explicitly_opened: false,
                session_scope: TodoSessionScopeKind::Standard,
            },
        );
        assert_eq!(
            native_harness_off.mode == TodoTrackingMode::NativeStructuredPlanTool,
            doc["hostHarnessIsolation"]["nativeModeUnaffected"]
                .as_bool()
                .expect("nativeModeUnaffected")
        );

        let matrix = doc["callerMatrix"].as_array().expect("callerMatrix");
        assert_eq!(matrix.len(), 9);
        for row in matrix {
            let caller = row["caller"].as_str().expect("caller");
            let can_mutate = row["canMutateTodo"].as_bool().expect("canMutateTodo");
            let can_read = row["canReceiveReadUpdates"]
                .as_bool()
                .expect("canReceiveReadUpdates");
            let (scope, permission_allows_mutation) = match caller {
                "local_owner" | "ssh_attach" | "mobile_standard" => {
                    (TodoSessionScopeKind::Standard, true)
                }
                "mobile_readonly" => (TodoSessionScopeKind::MobileReadonly, false),
                "work_task_closed" => (TodoSessionScopeKind::WorkTaskClosed, true),
                "read_only_explorer" => (TodoSessionScopeKind::ReadOnlyExplorer, true),
                "bot_or_role_session" => (TodoSessionScopeKind::Standard, false),
                "unattended_reject" => (TodoSessionScopeKind::UnattendedReject, false),
                "archived_or_deleted" => (TodoSessionScopeKind::ArchivedOrDeleted, false),
                other => panic!("unexpected callerMatrix entry: {other}"),
            };
            let decision = resolve_todo_tracking_mode(
                &native_cap,
                &TodoTrackingContext {
                    permission_allows_mutation,
                    host_harness_disabled: false,
                    native_confirmed_disabled: false,
                    work_task_todo_explicitly_opened: false,
                    session_scope: scope,
                },
            );
            let actual_can_mutate = matches!(
                decision.mode,
                TodoTrackingMode::NativeStructuredPlanTool | TodoTrackingMode::FallbackMcpTodoTool
            );
            assert_eq!(
                actual_can_mutate, can_mutate,
                "mutate mismatch for {caller}"
            );
            assert_eq!(
                decision.allows_read_updates, can_read,
                "read mismatch for {caller}"
            );
        }
    }

    #[test]
    fn boundary_validations_reject_nul_padding_duplicates_and_oversized_batches() {
        let base_entry = TodoPlanEntry {
            entry_id: "e1".to_owned(),
            native_id: None,
            position: 0,
            entry_revision: 1,
            text: "Step one".to_owned(),
            status: TodoStepStatus::Pending,
            source: TodoPlanSource::FallbackMcp,
            supersedes_id: None,
        };
        let base_env = TodoPlanChangeEnvelope {
            session_id: "sess-1".to_owned(),
            root_thread_id: "thr-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            attempt_id: "att-1".to_owned(),
            generation: 1,
            plan_id: "plan-1".to_owned(),
            source: TodoPlanSource::FallbackMcp,
            source_cursor: Some("cur-1".to_owned()),
            operation_id: "op-1".to_owned(),
            base_revision: 0,
            semantics: TodoPlanChangeSemantics::ReplaceComplete,
            entries: vec![base_entry.clone()],
            remove: Vec::new(),
            complete_input: true,
            confirmed: true,
            correlation_id: "corr-1".to_owned(),
        };
        assert!(base_env.validate().is_ok());

        let too_many: Vec<TodoPlanEntry> = (0..=SESSION_TODO_MAX_ENTRIES)
            .map(|i| TodoPlanEntry {
                entry_id: format!("e-{i}"),
                position: i as u32,
                ..base_entry.clone()
            })
            .collect();
        assert_eq!(
            TodoPlanChangeEnvelope {
                entries: too_many,
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::TooManyEntries)
        );

        assert_eq!(
            TodoPlanChangeEnvelope {
                session_id: " sess-1".to_owned(),
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::InvalidIdentifier)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                source_cursor: Some("cur\0bad".to_owned()),
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::InvalidCursor)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                remove: vec!["e1".to_owned()],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::RemoveNotAllowedForOp)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                semantics: TodoPlanChangeSemantics::Split,
                entries: vec![
                    TodoPlanEntry {
                        entry_id: "c1".to_owned(),
                        supersedes_id: Some("p1".to_owned()),
                        ..base_entry.clone()
                    },
                    TodoPlanEntry {
                        entry_id: "c2".to_owned(),
                        position: 1,
                        supersedes_id: Some("p1".to_owned()),
                        ..base_entry.clone()
                    },
                ],
                remove: vec!["p1".to_owned()],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::RemoveNotAllowedForOp)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                semantics: TodoPlanChangeSemantics::Patch,
                remove: vec!["e1".to_owned()],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::ConflictingEntryAndRemove)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                entries: vec![TodoPlanEntry {
                    text: "bad\0text".to_owned(),
                    ..base_entry.clone()
                }],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::EntryTextContainsNul)
        );
        for bad_id in [
            "id\nnewline",
            "id\rreturn",
            "id\ttab",
            "id\x1besc",
            "id\u{202E}bidi",
            "id\u{200B}zwsp",
            "id\u{061C}alm",
            "id\u{FEFF}bom",
            "id\u{2066}lri",
            "id\u{E0001}tag",
        ] {
            assert_eq!(
                TodoPlanChangeEnvelope {
                    source_cursor: Some(bad_id.to_owned()),
                    ..base_env.clone()
                }
                .validate(),
                Err(TodoValidationError::InvalidCursor),
                "cursor should reject control/bidi: {bad_id:?}"
            );
            assert_eq!(
                TodoPlanChangeEnvelope {
                    plan_id: bad_id.to_owned(),
                    ..base_env.clone()
                }
                .validate(),
                Err(TodoValidationError::InvalidIdentifier),
                "plan_id should reject control/bidi: {bad_id:?}"
            );
        }
        for bad_text in [
            "bad\rtext",
            "bad\x1btext",
            "bad\u{202E}text",
            "bad\u{2066}text",
        ] {
            assert_eq!(
                validate_entry_text(bad_text),
                Err(TodoValidationError::EntryTextContainsControlOrBidi),
                "entry text should reject control/bidi: {bad_text:?}"
            );
        }
        assert_eq!(
            TodoPlanChangeEnvelope {
                semantics: TodoPlanChangeSemantics::Split,
                entries: vec![
                    TodoPlanEntry {
                        entry_id: "c1".to_owned(),
                        supersedes_id: Some("p1".to_owned()),
                        ..base_entry.clone()
                    },
                    TodoPlanEntry {
                        entry_id: "c2".to_owned(),
                        position: 1,
                        supersedes_id: Some("p2".to_owned()),
                        ..base_entry.clone()
                    },
                ],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::SplitRequiresMultipleChildren)
        );
        assert_eq!(
            TodoPlanChangeEnvelope {
                semantics: TodoPlanChangeSemantics::Split,
                entries: vec![
                    TodoPlanEntry {
                        entry_id: "p1".to_owned(),
                        supersedes_id: Some("p1".to_owned()),
                        ..base_entry.clone()
                    },
                    TodoPlanEntry {
                        entry_id: "p2".to_owned(),
                        position: 1,
                        supersedes_id: Some("p1".to_owned()),
                        ..base_entry.clone()
                    },
                ],
                ..base_env.clone()
            }
            .validate(),
            Err(TodoValidationError::SelfSupersedesForbidden)
        );
        assert_eq!(
            ActiveTodoPlanSnapshot {
                plan_id: "plan-1".to_owned(),
                root_thread_id: "thr-1".to_owned(),
                generation: 1,
                plan_revision: 1,
                active: true,
                source: TodoPlanSource::FallbackMcp,
                turn_id: "turn-1".to_owned(),
                last_seq: 1,
                entries: vec![TodoPlanEntry {
                    entry_id: "e1".to_owned(),
                    supersedes_id: Some("e1".to_owned()),
                    ..base_entry
                }],
            }
            .validate(),
            Err(TodoValidationError::SelfSupersedesForbidden)
        );
        assert_eq!(
            FallbackTodoToolRequest {
                op: FallbackTodoOp::Split,
                operation_id: "op-split-bad-1".to_owned(),
                base_revision: 1,
                entries: vec![
                    FallbackTodoEntryInput {
                        entry_id: Some("c1".to_owned()),
                        text: "Child 1".to_owned(),
                        status: TodoStepWriteStatus::Pending,
                        supersedes_id: Some("p1".to_owned()),
                    },
                    FallbackTodoEntryInput {
                        entry_id: Some("c2".to_owned()),
                        text: "Child 2".to_owned(),
                        status: TodoStepWriteStatus::Pending,
                        supersedes_id: Some("p2".to_owned()),
                    },
                ],
                remove: Vec::new(),
                complete_input: false,
            }
            .validate(),
            Err(TodoValidationError::SplitRequiresMultipleChildren)
        );
        assert_eq!(
            FallbackTodoToolRequest {
                op: FallbackTodoOp::Split,
                operation_id: "op-split-bad-2".to_owned(),
                base_revision: 1,
                entries: vec![
                    FallbackTodoEntryInput {
                        entry_id: Some("p1".to_owned()),
                        text: "Self".to_owned(),
                        status: TodoStepWriteStatus::Pending,
                        supersedes_id: Some("p1".to_owned()),
                    },
                    FallbackTodoEntryInput {
                        entry_id: Some("c2".to_owned()),
                        text: "Child 2".to_owned(),
                        status: TodoStepWriteStatus::Pending,
                        supersedes_id: Some("p1".to_owned()),
                    },
                ],
                remove: Vec::new(),
                complete_input: false,
            }
            .validate(),
            Err(TodoValidationError::SelfSupersedesForbidden)
        );
    }
}
